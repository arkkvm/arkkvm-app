//! JSON-RPC message processor and broadcast helpers.

use std::sync::Arc;

use anyhow::{Result, anyhow};
use bytes::BytesMut;
use serde_json::Value;
use tracing::{error, info, trace, warn};
use webrtc::data_channel::{DataChannel, RTCDataChannelMessage};

use crate::error::{AppError, ErrorCode};
use crate::hardware::atx::ATXLedState;
use crate::hardware::usb::KeyboardState as HidKeyboardState;
use crate::jsonrpc::PROCESSOR;
use crate::jsonrpc::acl::{
    agent_forbidden_method, is_hid_method, log_rpc_error, session_restricted_as_agent,
};
use crate::jsonrpc::handlers;
use crate::jsonrpc::protocol::{
    JSONRPC_VERSION, JsonRpcError, JsonRpcEvent, JsonRpcRequest, JsonRpcResponse, error_response,
};
use crate::jsonrpc::registry::RpcRegistry;
use crate::module::rtc_response_params::OtaState;
use crate::session::Session;
use crate::web::get_global_app_state;

pub struct JsonRpcProcessor {
    registry: Arc<RpcRegistry>,
}

impl JsonRpcProcessor {
    /// Create new processor
    pub fn new(registry: Arc<RpcRegistry>) -> Self {
        Self { registry }
    }

    /// Handle JSON-RPC message
    pub async fn handle_message(
        &self,
        message: RTCDataChannelMessage,
        channel: Arc<dyn DataChannel>,
        session_id: String,
    ) {
        let request: JsonRpcRequest = match serde_json::from_slice(message.data.as_ref()) {
            Ok(req) => req,
            Err(e) => {
                warn!("Failed to parse JSON-RPC request: {}", e);
                if let Err(e) = self
                    .send_response(&error_response(JsonRpcError::parse_error(), None), &channel)
                    .await
                {
                    error!("Failed to send error response: {}", e);
                }
                return;
            }
        };
        info!("RPC handle_message request: {:?}", request);

        if agent_forbidden_method(&request.method)
            && session_restricted_as_agent(&session_id).await
        {
            warn!(
                "RPC method '{}' forbidden for agent (session {})",
                request.method, session_id
            );
            if request.id.is_some() {
                let err = JsonRpcError::from_app(
                    &AppError::new(ErrorCode::ForbiddenForAgent)
                        .with_message("RPC method forbidden for agent"),
                );
                if let Err(e) = self.send_response(&error_response(err, request.id), &channel).await {
                    error!("Failed to send forbiddenForAgent response: {}", e);
                }
            }
            return;
        }

        if is_hid_method(&request.method)
            && !crate::control_lease::allows_hid(&session_id).await
        {
            crate::control_lease::note_hid_denied();
            if request.id.is_some() {
                let err = JsonRpcError::from_app(
                    &AppError::new(ErrorCode::ControlDenied)
                        .with_message("HID blocked: session does not hold control"),
                );
                if let Err(e) = self.send_response(&error_response(err, request.id), &channel).await {
                    error!("Failed to send controlDenied response: {}", e);
                }
            }
            return;
        }

        let handler = match self.registry.get_handler(&request.method) {
            Some(h) => h,
            None => {
                warn!("Method not found: {}", request.method);
                if let Err(e) = self
                    .send_response(
                        &error_response(JsonRpcError::method_not_found(), request.id),
                        &channel,
                    )
                    .await
                {
                    error!("Failed to send error response: {}", e);
                }
                return;
            }
        };

        let result = handler.call_async(request.params, session_id.as_str()).await;

        match result {
            Ok(result) => {
                // JSON-RPC 2.0: notification (no id) must not get a response — saves ~60 serializations+sends/sec for input_unstable
                if request.id.is_some() {
                    let response = JsonRpcResponse {
                        jsonrpc: JSONRPC_VERSION.to_string(),
                        result: Some(result),
                        error: None,
                        id: request.id,
                    };
                    if let Err(e) = self.send_response(&response, &channel).await {
                        error!("Failed to send response: {}", e);
                    }
                }
            }
            Err(e) => {
                let rpc_err = JsonRpcError::from_handler_error(&e);
                log_rpc_error(&request.method, &session_id, &rpc_err);
                if request.id.is_some() {
                    if let Err(e) = self.send_response(&error_response(rpc_err, request.id), &channel).await
                    {
                        error!("Failed to send error response: {}", e);
                    }
                }
            }
        }
    }

    /// Handle JSON-RPC message
    pub async fn handle_input_message(&self, message: RTCDataChannelMessage, session_id: String) {
        let request: JsonRpcRequest = match serde_json::from_slice(message.data.as_ref()) {
            Ok(req) => req,
            Err(e) => {
                warn!("RPC input Failed to parse JSON-RPC request: {}", e);
                return;
            }
        };

        if is_hid_method(&request.method)
            && !crate::control_lease::allows_hid(&session_id).await
        {
            crate::control_lease::note_hid_denied();
            return;
        }

        let handler = match self.registry.get_handler(&request.method) {
            Some(h) => h,
            None => {
                warn!("RPC input Method not found: {}", request.method);
                return;
            }
        };

        if let Err(e) = handler.call_async(request.params, session_id.as_str()).await {
            error!("RPC input handler requested method '{}' error: {}", request.method, e);
        }
    }

    /// Send response via RPC data channel
    async fn send_response(
        &self,
        response: &JsonRpcResponse,
        channel: &Arc<dyn DataChannel>,
    ) -> Result<()> {
        let message_bytes = serde_json::to_vec(response)?;
        trace!("Sending JSON-RPC response: {} bytes", message_bytes.len());

        if let Err(e) = channel.send(BytesMut::from(message_bytes.as_slice())).await {
            return Err(anyhow!("Failed to send RPC response: {}", e));
        }
        // } else {
        //     warn!("No RPC channel available for session: {}", session.id);
        // }

        Ok(())
    }

    /// Send event (notification) via RPC data channel
    pub async fn send_event(
        &self,
        method: &str,
        params: Option<Value>,
        session: Arc<Session>,
    ) -> Result<()> {
        let event = JsonRpcEvent {
            jsonrpc: JSONRPC_VERSION.to_string(),
            method: method.to_string(),
            params,
        };
        let message_bytes = serde_json::to_vec(&event)?;
        trace!("Sending JSON-RPC event: method={}, {} bytes", method, message_bytes.len());

        // Clone channel handle first so the RwLock read guard is dropped
        // before awaiting send(), avoiding lock-holding across await.
        let rpc_channel = session.rpc_channel.read().await.clone();
        if let Some(rpc_channel) = rpc_channel {
            if let Err(e) = rpc_channel.send(BytesMut::from(message_bytes.as_slice())).await {
                return Err(anyhow!("Failed to send RPC event: {}", e));
            }
        } else {
            warn!("No RPC channel available for session: {}", session.id);
        }

        Ok(())
    }
}

/// Broadcast helpers to the user-role session over RPC
pub async fn broadcast_usb_state(state: String) {
    let _ = handlers::set_usb_state(state.clone());
    if let Some(session) =
        get_global_app_state().get_session_for_role(crate::session::SessionRole::User).await
    {
        let params = serde_json::Value::String(state);
        if let Err(e) = PROCESSOR.send_event("usbState", Some(params), session).await {
            warn!("Failed to send usbState event: {}", e);
        }
    }
}

pub async fn broadcast_keyboard_led_state(state: HidKeyboardState) {
    let _ = handlers::set_keyboard_led_state(state);
    if let Some(session) =
        get_global_app_state().get_session_for_role(crate::session::SessionRole::User).await
    {
        let params = serde_json::to_value(state).unwrap_or(serde_json::json!({}));
        if let Err(e) = PROCESSOR.send_event("keyboardLedState", Some(params), session).await {
            warn!("Failed to send keyboardLedState event: {}", e);
        }
    }
}

// pub async fn broadcast_virtual_cm_state(state: VirtualCMState) {
//     if let Some(session_id) = get_current_session().await {
//         let mut session = Session::new(session_id.clone());
//         if let Some(rpc_channel) = get_rpc_channel(&session_id).await {
//             session.rpc_channel = Some(rpc_channel);
//         }
//         let processor = JsonRpcProcessor::new(Arc::new(create_default_registry()));
//         let params = serde_json::to_value(state).unwrap_or(serde_json::json!({}));
//         if let Err(e) = processor.send_event("useMedia", Some(params), &session).await {
//             warn!("Failed to send useMedia event: {:?}", e);
//         }
//         info!("broadcast_virtual_cm_state Send Using media: {:?}, finished", state);
//     }
// }

pub async fn broadcast_atx_led_state(state: &ATXLedState) -> Result<()> {
    if let Some(session) =
        get_global_app_state().get_session_for_role(crate::session::SessionRole::User).await
    {
        let params = serde_json::to_value(state).unwrap_or(serde_json::json!({}));
        if let Err(e) = PROCESSOR.send_event("atxState", Some(params), session).await {
            warn!("Failed to send atxState event: {:?}", e);
            return Err(anyhow!("Failed to send atxState event: {:?}", e));
        }
        return Ok(());
    }
    Err(anyhow!("No session found"))
}

pub async fn broadcast_ota_state(state: OtaState) {
    if let Some(session) =
        get_global_app_state().get_session_for_role(crate::session::SessionRole::User).await
    {
        let params = serde_json::to_value(&state).unwrap_or(serde_json::json!({}));
        if let Err(e) = PROCESSOR.send_event("otaState", Some(params), session).await {
            warn!("Failed to send OTA State event: {:?}", e);
        }
    }
}
