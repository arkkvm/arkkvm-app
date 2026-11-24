use std::io::ErrorKind;

use anyhow::Result;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::RwLock;
use tokio::sync::watch;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{Error, Message};
use tracing::{debug, error, info, warn};

use super::types::{CloudConnectionState, WebRTCSessionRequest};
use super::{CLOUD_WEBSOCKET_CONNECT_TIMEOUT, WEBSOCKET_LIVENESS_TIMEOUT, WEBSOCKET_PING_INTERVAL};
use crate::cloud::manager::get_cloud_manager;
use crate::{common, ota};

struct CloudConnectionHandle {
    tx: tokio::sync::mpsc::UnboundedSender<Message>,
    shutdown: watch::Sender<bool>,
}

// Publish the sender and cancellation signal together.
static CLOUD_WS_TX: tokio::sync::OnceCell<RwLock<Option<CloudConnectionHandle>>> =
    tokio::sync::OnceCell::const_new();

async fn cloud_ws_set_tx(tx: Option<CloudConnectionHandle>) {
    let cell = CLOUD_WS_TX.get_or_init(|| async { RwLock::new(None) }).await;
    *cell.write().await = tx;
}

pub async fn cloud_ws_send_json(value: &serde_json::Value) -> anyhow::Result<()> {
    let cell = CLOUD_WS_TX.get_or_init(|| async { RwLock::new(None) }).await;
    if let Some(connection) = cell.read().await.as_ref() {
        connection.tx.send(Message::Text(value.to_string().as_str().into()))?;
        Ok(())
    } else {
        anyhow::bail!("cloud ws tx not available")
    }
}

pub async fn cloud_ws_close() -> Result<()> {
    let cell = CLOUD_WS_TX.get_or_init(|| async { RwLock::new(None) }).await;
    if let Some(connection) = cell.write().await.take() {
        // Local teardown must not wait for a network write to complete.
        let _ = connection.shutdown.send(true);
    }
    Ok(())
}

/// Cloud WebSocket client for handling cloud connections
#[derive(Clone)]
pub struct CloudWebSocketClient {
    cloud_clock: Option<(u64, std::time::Instant)>,
    setup_tasks: std::sync::Arc<tokio::sync::Mutex<Vec<(String, tokio::task::JoinHandle<()>)>>>,
    url: String,
    token: String,
    device_id: String,
    write_tx: Option<tokio::sync::mpsc::UnboundedSender<Message>>,
    authorization: std::sync::Arc<tokio::sync::Mutex<super::authorization::AuthorizationLeases>>,
}

impl CloudWebSocketClient {
    pub fn new(url: String, token: String, device_id: String) -> Self {
        Self {
            url,
            token,
            device_id,
            write_tx: None,
            authorization: Default::default(),
            cloud_clock: None,
            setup_tasks: Default::default(),
        }
    }

    /// Connect to cloud WebSocket and handle messages
    pub async fn connect(&mut self) -> Result<()> {
        let result = self.connect_inner().await;
        self.write_tx = None;
        cloud_ws_set_tx(None).await;
        for (_, task) in self.setup_tasks.lock().await.drain(..) {
            task.abort();
            let _ = task.await;
        }
        self.authorization.lock().await.clear();
        close_all_cloud_sessions().await;
        result
    }

    async fn connect_inner(&mut self) -> Result<()> {
        let ws_url = self.url.replace("https://", "wss://").replace("http://", "ws://");
        info!("Connecting to cloud WebSocket: {}", ws_url);

        // Build handshake request with headers
        let mut req = ws_url.clone().into_client_request()?;
        {
            let current_version = ota::get_current_version(false).await?;
            let app_version = current_version.app_version.clone();
            let web_version = current_version.web_version.clone();

            let headers = req.headers_mut();
            headers.insert("X-Device-ID", HeaderValue::from_str(&self.device_id)?);
            headers.insert("X-Cloud-Session-Auth", HeaderValue::from_static("lease-v1"));
            headers.insert("X-App-Version", HeaderValue::from_str(app_version.as_str())?);
            headers
                .insert("Authorization", HeaderValue::from_str(&format!("Bearer {}", self.token))?);
            headers.insert("x-web-version", HeaderValue::from_str(web_version.as_str())?);
            headers.insert("X-ignore-ping", HeaderValue::from_str("true")?);
        }

        // Connect with request (no initial auth message)
        let handshake_started = std::time::Instant::now();
        let (ws_stream, response) =
            match tokio::time::timeout(CLOUD_WEBSOCKET_CONNECT_TIMEOUT, connect_async(req)).await {
                Ok(Ok(pair)) => pair,
                Ok(Err(e)) => return Err(e.into()),
                Err(_) => {
                    anyhow::bail!(
                        "Cloud WebSocket connect timed out after {:?}",
                        CLOUD_WEBSOCKET_CONNECT_TIMEOUT
                    );
                }
            };
        let server_ms = response
            .headers()
            .get("X-Cloud-Time-Ms")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or_else(|| anyhow::anyhow!("Cloud clock handshake required"))?;
        self.cloud_clock = Some((server_ms, handshake_started));
        let (mut write, mut read) = ws_stream.split();
        info!("Cloud WebSocket connection established");

        // Create channel for sending messages
        let (write_tx, mut write_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        self.write_tx = Some(write_tx.clone());
        cloud_ws_set_tx(Some(CloudConnectionHandle {
            tx: write_tx.clone(),
            shutdown: shutdown_tx.clone(),
        }))
        .await;

        // The handshake has completed, so the manager may now report the
        // cloud connection as Connected (it stays Connecting until here).
        get_cloud_manager().set_state(CloudConnectionState::Connected);

        // Spawn task to handle outgoing messages
        let shutdown_tx_write = shutdown_tx.clone();
        let write_task = tokio::spawn(async move {
            while let Some(msg) = write_rx.recv().await {
                let is_close = matches!(&msg, Message::Close(_));
                if is_close {
                    info!("WebSocket connection closed by device");
                }
                if let Err(e) = write.send(msg).await {
                    error!("Failed to send message to cloud: {}", e);
                    let _ = shutdown_tx_write.send(true);
                    break;
                }
                if is_close {
                    let _ = shutdown_tx_write.send(true);
                    break;
                }
            }
        });

        let shutdown_tx_ping = shutdown_tx.clone();
        let ping_task = tokio::spawn(async move {
            loop {
                tokio::time::sleep(WEBSOCKET_PING_INTERVAL).await;
                if write_tx.send(Message::Ping(bytes::Bytes::new())).is_err() {
                    warn!("Failed to send ping to cloud: channel closed");
                    let _ = shutdown_tx_ping.send(true);
                    break;
                }
            }
        });

        // Handle incoming messages. `last_inbound` tracks the most recent
        // frame of any kind: the cloud answers every protocol Ping with a
        // Pong, so a healthy connection never stays silent for long. A socket
        // stranded by an address change keeps accepting outbound bytes into
        // the kernel buffer but never receives anything again — the liveness
        // deadline below is what detects that zombie and forces a reconnect.
        info!("Cloud WebSocket Starting to handle incoming messages");
        let mut last_inbound = tokio::time::Instant::now();
        loop {
            let remaining =
                WEBSOCKET_LIVENESS_TIMEOUT.checked_sub(last_inbound.elapsed()).unwrap_or_default();
            tokio::select! {
                biased;
                changed = shutdown_rx.changed() => {
                    if changed.is_ok() && *shutdown_rx.borrow_and_update() {
                        info!("Cloud WebSocket shutdown requested, closing read loop");
                        break;
                    }
                }
                msg = tokio::time::timeout(remaining, read.next()) => {
                    match msg {
                        Err(_) => {
                            warn!(
                                "Cloud WebSocket liveness timeout: no inbound frame for {:?}, closing to reconnect",
                                WEBSOCKET_LIVENESS_TIMEOUT
                            );
                            write_task.abort();
                            ping_task.abort();
                            cloud_ws_set_tx(None).await;
                            anyhow::bail!(
                                "cloud websocket liveness timeout: no inbound frame for {:?}",
                                WEBSOCKET_LIVENESS_TIMEOUT
                            );
                        }
                        Ok(None) => break,
                        Ok(Some(Ok(msg))) => {
                            last_inbound = tokio::time::Instant::now();
                            match msg {
                                Message::Text(text) => {
                                    if let Err(e) = self.handle_message(&text).await {
                                        error!("Failed to handle message: {}", e);
                                    }
                                }
                                Message::Close(_) => {
                                    info!("WebSocket connection closed by server");
                                    break;
                                }
                                Message::Ping(data) => {
                                    if let Some(tx) = &self.write_tx {
                                        let _ = tx.send(Message::Pong(data));
                                    }
                                }
                                Message::Pong(_) => {
                                    debug!("Received pong from cloud");
                                }
                                _ => {}
                            }
                        },
                        Ok(Some(Err(e))) => {
                            match e {
                                Error::Io(io_err) if io_err.kind() == ErrorKind::UnexpectedEof => {
                                    info!(
                                        "WebSocket connection closed by peer without close_notify (UnexpectedEof)"
                                    );
                                    write_task.abort();
                                    ping_task.abort();
                                    cloud_ws_set_tx(None).await;
                                    return Err(io_err.into());
                                }
                                Error::ConnectionClosed => {
                                    info!("WebSocket connection closed by peer");
                                    break;
                                }
                                _ => {
                                    error!("WebSocket error: {}", e);
                                    write_task.abort();
                                    ping_task.abort();
                                    cloud_ws_set_tx(None).await;
                                    return Err(e.into());
                                }
                            }
                        }
                    }
                }
            }
        }
        info!("Cloud WebSocket connection closed");

        // Cancel the write and ping tasks
        write_task.abort();
        ping_task.abort();
        cloud_ws_set_tx(None).await;
        Ok(())
    }

    fn authorization_deadline(&self, expiry: u64) -> Option<std::time::Instant> {
        let (server_ms, anchor) = self.cloud_clock?;
        let now = std::time::Instant::now();
        super::authorization::anchored_deadline(expiry, server_ms, anchor, now)
    }

    /// Handle incoming WebSocket messages
    async fn handle_message(&self, message: &str) -> Result<()> {
        let parsed: Value = serde_json::from_str(message).map_err(|e| {
            error!("Failed to parse WebSocket message: {}, message: {}", e, message);
            anyhow::anyhow!("Invalid JSON message: {}", e)
        })?;

        if let Some(msg_type) = parsed.get("type").and_then(|v| v.as_str()) {
            match msg_type {
                "ping" => {
                    debug!("Received ping from cloud");
                    self.send_pong().await?;
                }
                "offer" => {
                    self.start_session_request(&parsed).await?;
                }
                "new-ice-candidate" => {
                    if let Some(session_id) = parsed.get("session_id").and_then(|v| v.as_str()) {
                        if let Some(data) = parsed.get("data") {
                            if let Some(session) = crate::web::get_global_app_state()
                                .get_session_by_id(session_id)
                                .await
                            {
                                let candidate_json = serde_json::to_string(data)?;
                                if let Err(e) = session.add_ice_candidate(&candidate_json).await {
                                    warn!("Failed to add ICE candidate: {}", e);
                                }
                            } else {
                                warn!("No session {} for inbound cloud ICE candidate", session_id);
                            }
                        }
                    } else {
                        warn!(
                            "Dropping cloud ICE candidate without top-level session_id (fail-closed)"
                        );
                    }
                }
                "session_request" => {
                    self.start_session_request(&parsed).await?;
                }
                "session_authorization" => {
                    let client_id = super::signaling_frame::parse_client_id(&parsed)
                        .ok_or_else(|| anyhow::anyhow!("Missing authorization client id"))?;
                    let expires = parsed
                        .get("authorizationExpiresAt")
                        .and_then(Value::as_u64)
                        .and_then(|expiry| self.authorization_deadline(expiry))
                        .ok_or_else(|| anyhow::anyhow!("Invalid authorization lease"))?;
                    self.authorization.lock().await.renew(
                        &client_id,
                        expires,
                        std::time::Instant::now(),
                    );
                }
                "session_close" => {
                    info!("Received session close request from cloud");
                    self.handle_session_close(&parsed).await?;
                }
                "error" => {
                    error!("Received error from cloud: {}", parsed);
                    self.handle_cloud_error(&parsed).await?;
                }
                _ => {
                    warn!("Unknown message type from cloud: {}", msg_type);
                }
            }
        }

        Ok(())
    }

    /// Handle WebRTC session requests from cloud.
    ///
    /// No identity check here (doc 05 §2): the relayed offer is already
    /// authorized by the cloud (the client WS passed BelongsToUser); the
    /// legacy oidcGoogle comparison below never executed (serde rename
    /// mismatch, F2) and its token was stale anyway (F9).
    async fn start_session_request(&self, message: &Value) -> Result<()> {
        let client_id = super::signaling_frame::parse_client_id(message)
            .ok_or_else(|| anyhow::anyhow!("Cloud authorization requires client id"))?;

        if let Some(data) = message.get("data") {
            let request: WebRTCSessionRequest = serde_json::from_value(data.clone())?;

            let deadline = self
                .authorization_deadline(request.authorization_expires_at)
                .ok_or_else(|| anyhow::anyhow!("Cloud authorization lease required"))?;
            let mut tasks = self.setup_tasks.lock().await;
            tasks.retain(|(_, task)| !task.is_finished());
            if tasks.len() >= 16 || tasks.iter().any(|(id, _)| id == &client_id) {
                anyhow::bail!("Cloud session setup already pending or capacity reached");
            }
            self.authorization.lock().await.grant(&client_id, deadline);
            let setup_id = client_id.clone();
            let client = self.clone();
            let task = tokio::spawn(async move {
                if let Err(error) =
                    client.create_cloud_webrtc_session(request, Some(client_id)).await
                {
                    error!("Cloud session setup failed: {}", error);
                }
            });
            tasks.push((setup_id, task));
        }

        Ok(())
    }

    /// Create WebRTC session for cloud connection
    async fn create_cloud_webrtc_session(
        &self,
        request: WebRTCSessionRequest,
        client_id: Option<String>,
    ) -> Result<()> {
        use crate::session::SessionRole;
        use crate::state::ClaimRoleResult;
        use crate::web::get_global_app_state;
        use crate::webrtc::{IceServerConfig, SessionConfig, get_webrtc_api, resolve_ice_servers};

        // Get global app state
        let app_state = get_global_app_state().clone();

        // Get WebRTC API
        let webrtc_api = get_webrtc_api().await;

        let role = match request.client_type.as_deref() {
            None | Some("") => SessionRole::User,
            Some(s) => {
                SessionRole::parse(s).ok_or_else(|| anyhow::anyhow!("Invalid clientType: {s}"))?
            }
        };

        let credentialed: Vec<IceServerConfig> = request
            .ice_servers_cred
            .into_iter()
            .map(|c| IceServerConfig {
                urls: c.urls,
                username: c.username,
                credential: c.credential,
            })
            .collect();
        // Prefer iceServersCred (TURN) when present; else bare iceServers (STUN).
        let ice_servers = resolve_ice_servers(credentialed, request.ice_servers);

        // Create session configuration
        let session_config = SessionConfig {
            ice_servers,
            local_ip: request.ip.and_then(|ip| ip.parse().ok()),
            is_cloud: true, // Mark as cloud session
            role,
            cloud_client_id: client_id.clone(),
        };

        // Generate session ID
        let session_id = uuid::Uuid::new_v4().to_string();

        // Create new WebRTC session
        let session =
            webrtc_api.new_session(session_config, session_id.clone()).await.map_err(|e| {
                error!("Failed to create cloud WebRTC session: {}", e);
                anyhow::anyhow!("Failed to create WebRTC session: {}", e)
            })?;

        let session_id = session.id.clone();
        let authorization = self.authorization.clone();
        let client_key = client_id.clone().ok_or_else(|| anyhow::anyhow!("Missing client id"))?;
        let guarded_id = session_id.clone();
        let guarded_state = app_state.clone();
        // This task runs even while SDP setup or the cloud reader is stalled.
        tokio::spawn(async move {
            loop {
                if guarded_state.get_session_by_id(&guarded_id).await.is_none() {
                    break;
                }
                if !authorization.lock().await.valid(&client_key, std::time::Instant::now()) {
                    crate::webrtc::remove_and_close_session(&guarded_state, &guarded_id).await;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        });

        // Exchange SDP offer/answer. new_session registers the session, so every
        // subsequent setup error must remove it and close its peer connection.
        let answer = match session.exchange_offer(&request.sd).await {
            Ok(answer) => answer,
            Err(e) => {
                error!("Failed to exchange SDP offer: {}", e);
                crate::webrtc::remove_and_close_session(&app_state, &session_id).await;
                return Err(anyhow::anyhow!("Failed to exchange SDP offer: {}", e));
            }
        };

        if !self
            .authorization
            .lock()
            .await
            .valid(client_id.as_deref().unwrap_or(""), std::time::Instant::now())
        {
            crate::webrtc::remove_and_close_session(&app_state, &session_id).await;
            anyhow::bail!("Cloud authorization expired during setup");
        }
        match crate::webrtc::claim_and_activate_session(app_state.clone(), session.clone()).await? {
            ClaimRoleResult::Accepted { .. } => {}
            ClaimRoleResult::RejectedOccupied => {
                let err = super::signaling_frame::build_agent_occupied_error(
                    &session_id,
                    client_id.as_deref(),
                );
                if let Some(tx) = &self.write_tx {
                    let message = Message::Text(err.to_string().as_str().into());
                    let _ = tx.send(message);
                }
                crate::webrtc::remove_and_close_session(&app_state, &session_id).await;
                return Err(anyhow::anyhow!("Agent session slot is already occupied"));
            }
            ClaimRoleResult::RejectedMcpDisabled => {
                let err = super::signaling_frame::build_agent_mcp_disabled_error(
                    &session_id,
                    client_id.as_deref(),
                );
                if let Some(tx) = &self.write_tx {
                    let message = Message::Text(err.to_string().as_str().into());
                    let _ = tx.send(message);
                }
                crate::webrtc::remove_and_close_session(&app_state, &session_id).await;
                return Err(anyhow::anyhow!("MCP is disabled on the device"));
            }
            ClaimRoleResult::NotRegistered => {
                crate::webrtc::remove_and_close_session(&app_state, &session_id).await;
                return Err(anyhow::anyhow!("session is no longer registered"));
            }
        }

        // Send response back to cloud only after successful claim
        if let Err(e) = self
            .send_session_response(&answer, &session_id, Some(role.as_str()), client_id.as_deref())
            .await
        {
            crate::webrtc::remove_and_close_session(&app_state, &session_id).await;
            return Err(e);
        }

        info!("Cloud WebRTC session created successfully with id: {}", &session_id);
        Ok(())
    }

    /// Send session response back to cloud
    async fn send_session_response(
        &self,
        answer: &str,
        session_id: &str,
        client_type: Option<&str>,
        client_id: Option<&str>,
    ) -> Result<()> {
        let response =
            super::signaling_frame::build_answer_frame(answer, session_id, client_type, client_id);

        if let Some(tx) = &self.write_tx {
            let message = Message::Text(response.to_string().as_str().into());
            tx.send(message)
                .map_err(|_| anyhow::anyhow!("Failed to send session response to cloud"))?;
            info!("Session response sent to cloud successfully");
        } else {
            return Err(anyhow::anyhow!("WebSocket write channel not available"));
        }

        Ok(())
    }

    /// Send pong response to cloud
    async fn send_pong(&self) -> Result<()> {
        let pong_message = json!({
            "type": "pong",
            "timestamp": chrono::Utc::now().timestamp()
        });

        if let Some(tx) = &self.write_tx {
            let message = Message::Text(pong_message.to_string().as_str().into());
            tx.send(message).map_err(|_| anyhow::anyhow!("Failed to send pong to cloud"))?;
            debug!("Sent pong to cloud");
        }

        Ok(())
    }

    /// Handle session close request from cloud
    async fn handle_session_close(&self, message: &Value) -> Result<()> {
        use crate::web::get_global_app_state;

        // Only cloud sessions minted for this cloud client may be closed here.
        if let Some(client_id) = super::signaling_frame::parse_client_id(message) {
            self.authorization.lock().await.revoke(&client_id);
            let state = get_global_app_state();
            let ids: Vec<String> = state
                .sessions
                .read()
                .await
                .values()
                .filter(|s| s.is_cloud && s.cloud_client_id.as_deref() == Some(client_id.as_str()))
                .map(|s| s.id.clone())
                .collect();
            for id in ids {
                crate::webrtc::remove_and_close_session(&state, &id).await;
                self.send_session_close_confirmation(&id).await?;
            }
        } else {
            anyhow::bail!("Cloud session close requires client id");
        }

        Ok(())
    }

    /// Send session close confirmation to cloud
    async fn send_session_close_confirmation(&self, session_id: &str) -> Result<()> {
        let response = json!({
            "type": "session_close_confirmation",
            "data": {
                "session_id": session_id,
                "status": "closed"
            }
        });

        if let Some(tx) = &self.write_tx {
            let message = Message::Text(response.to_string().as_str().into());
            tx.send(message)
                .map_err(|_| anyhow::anyhow!("Failed to send session close confirmation"))?;
        }

        Ok(())
    }

    /// Handle error messages from cloud
    async fn handle_cloud_error(&self, message: &Value) -> Result<()> {
        if let Some(error_data) = message.get("data") {
            let error_msg =
                error_data.get("message").and_then(|m| m.as_str()).unwrap_or("Unknown error");
            let error_code = error_data.get("code").and_then(|c| c.as_str()).unwrap_or("unknown");

            error!("Cloud error [{}]: {}", error_code, error_msg);

            // Handle specific error codes
            match error_code {
                "auth_failed" => {
                    error!("Authentication failed with cloud");
                    // Could trigger re-authentication here
                }
                "session_not_found" => {
                    warn!("Cloud requested non-existent session");
                }
                _ => {
                    warn!("Unhandled cloud error: {}", error_msg);
                }
            }
        }

        Ok(())
    }
}

/// Cloud disconnect/unbind never tears down an independent LAN session.
pub(crate) async fn close_all_cloud_sessions() {
    let state = crate::web::get_global_app_state();
    let ids: Vec<String> =
        state.sessions.read().await.values().filter(|s| s.is_cloud).map(|s| s.id.clone()).collect();
    for id in ids {
        crate::webrtc::remove_and_close_session(&state, &id).await;
    }
}
