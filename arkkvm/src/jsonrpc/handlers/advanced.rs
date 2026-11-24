//! advanced RPC handlers.

#![allow(unused_imports)]

use std::sync::OnceLock;

use anyhow::Result;
use bytes::BytesMut;

use crate::error::{AppError, ErrorCode};
use crate::hardware::atx::ATXPowerAction;
use parking_lot::{Mutex, RwLock};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Duration;
use tracing::{debug, error, info, warn};
use uuid::Uuid;
use webrtc::data_channel::RTCDataChannelInit;

use crate::cloud::types::{CloudConnectionState, CloudState};
use crate::cloud::CloudManager;
use crate::config::get_config_manager;
use crate::config::types::{NetworkConfig, UISwitch, UsbConfig, VirtualMediaItem};
use crate::hardware::hdmi::edid;
use crate::hardware::usb::KeyboardState as HidKeyboardState;
use crate::hardware::usb as usb_mod;
use crate::hardware::usb::UsbDeviceType;
use crate::hardware::usb::storage::{
    self as storage_mod, FileTransferState, FileTransferTarget,
};
use crate::jiggler::JigglerConfig;
use crate::module::rtc_request_params::{
    ATXPowerParams, LocalFileDownloadParams, SettingSwitchParams, SshKeyParam, TailscaleParams,
    VirtualMediaListParams,
};
use crate::module::rtc_response_params::{GuiSettingsResponse, StartDownloadResponse};
use crate::network::{self, NetworkInterfaceState, RpcIPv6Address, RpcNetworkState};
use crate::services::gui_pipeline;
use crate::services::local_file::{self, ByteRange, DataChannelBackpressure};
use crate::web::get_global_app_state;
use crate::webrtc::{DcCallbacks, spawn_dc_events, wait_dc_open};
use crate::{audio, config, jiggler, ota, plugin, zenoh_bus};

use super::types::*;
use super::basic::{RebootParams, reboot};
use super::usb::{SetUsbDevicesParams, UsbDeviceStateParams, UsbDevicesState};


/// Reset configuration to defaults and persist
pub async fn reset_config() -> Result<Value> {
    let config_manager = get_config_manager();
    let default_config = crate::config::types::Config::default();

    // disable microphone emulation
    crate::jsonrpc::handlers::set_microphone_emulation(SettingSwitchParams {
        enabled: default_config.microphone_emulation.unwrap_or(false),
    })
    .await?;

    // MCP / SSH Forwarding off first (cascades NIC off so setUsbDevices can use default NIC=false)
    crate::jsonrpc::handlers::set_mcp_enabled(SettingSwitchParams { enabled: false }).await?;

    // reset usb devices to default
    crate::jsonrpc::handlers::set_usb_devices(SetUsbDevicesParams {
        devices: UsbDevicesState {
            absolute_mouse: default_config.usb_devices.absolute_mouse,
            relative_mouse: default_config.usb_devices.relative_mouse,
            keyboard: default_config.usb_devices.keyboard,
            mass_storage: default_config.usb_devices.mass_storage_vm,
            microphone: default_config.usb_devices.microphone,
            network_adapter: default_config.usb_devices.network_adapter.clone(),
        },
    })
    .await?;

    // reset USB max_speed to high-speed (force_full_speed off)
    crate::jsonrpc::handlers::set_usb_full_speed(SettingSwitchParams { enabled: false }).await?;

    config_manager
        .update(|cfg| {
            cfg.auto_update_enabled = default_config.auto_update_enabled;
            cfg.jiggler_config = default_config.jiggler_config;
            cfg.jiggler_enabled = default_config.jiggler_enabled;
            cfg.keyboard_layout = default_config.keyboard_layout;
            cfg.keyboard_macros = default_config.keyboard_macros;
            cfg.audio_playback = default_config.audio_playback;
            cfg.usb_devices = default_config.usb_devices;
            cfg.display_max_brightness = default_config.display_max_brightness;
            cfg.display_dim_after_sec = default_config.display_dim_after_sec;
            cfg.display_off_after_sec = default_config.display_off_after_sec;
            cfg.local_auth_mode = default_config.local_auth_mode;
            cfg.hashed_password = default_config.hashed_password;
            cfg.cloud_token = default_config.cloud_token;
            cfg.owner_user_id = default_config.owner_user_id;
            cfg.local_auth_token = default_config.local_auth_token;
            cfg.dev_channel_enabled = default_config.dev_channel_enabled;
            cfg.local_loopback_only = default_config.local_loopback_only;
            cfg.microphone_emulation = default_config.microphone_emulation;
            cfg.mcp_enabled = default_config.mcp_enabled;
            cfg.ssh_forwarding_enabled = default_config.ssh_forwarding_enabled;
            cfg.virtual_media_list = default_config.virtual_media_list;
            cfg.file_transfer_target = default_config.file_transfer_target;
            // Video / Audio Quality
            cfg.video_quality = default_config.video_quality;
            cfg.audio_quality = default_config.audio_quality;
            // HTTPS mode
            cfg.tls_mode = default_config.tls_mode;
            // USB Device Identifiers
            cfg.usb_config = default_config.usb_config;
            cfg.wake_on_lan_devices = default_config.wake_on_lan_devices;
            cfg.active_extension = default_config.active_extension;
            cfg.ui_switch = default_config.ui_switch;
            cfg.default_log_level = default_config.default_log_level;
            // Remote (cloud endpoint)
            cfg.cloud_url = default_config.cloud_url;
            cfg.cloud_app_url = default_config.cloud_app_url;
            // Device Display rotation (persisted field; live pipeline reset below)
            cfg.display_rotation = default_config.display_rotation;
            // Stale auth session material (mode itself is reset above)
            cfg.local_csrf_token = default_config.local_csrf_token;
            cfg.local_auth_token_expires_at = default_config.local_auth_token_expires_at;
            cfg.local_agent_auth_token = default_config.local_agent_auth_token;
            cfg.local_agent_csrf_token = default_config.local_agent_csrf_token;
            cfg.local_agent_auth_token_expires_at = default_config.local_agent_auth_token_expires_at;
            // network_config is intentionally NOT reset here (would drop the user's
            // connection); use the dedicated resetNetworkFactory RPC. device_id is
            // hardware-derived and needs no reset.
        })
        .await?;

    edid::update_edid(None).await?;

    let gui_config = gui_pipeline::ServerConfig::default();
    gui_pipeline::set_brightness(gui_config.luminance).await?;
    gui_pipeline::set_dark_screen_time(gui_config.dark_screen_time).await?;
    gui_pipeline::set_sleep_time(gui_config.sleep_time).await?;
    // Device Display: restore default orientation (UI process persists it to ui_config.conf)
    gui_pipeline::set_orientation(gui_config.orientation).await?;

    // Troubleshooting mode: remove devmode.enable flag and stop SSH (best-effort)
    config::set_dev_mode_state(false).await?;
    let _ = network::ssh::stop_sshd().await;

    plugin::reset_tailscale().await?;
    info!("Configuration reset to default and saved");
    Ok(Value::Null)
}

pub async fn factory_reset() -> Result<Value> {
    for path in [config::CONFIG_DIR, network::ssh::SSH_KEY_DIR, ota::OTA_PACKAGE_ROOT_PATH] {
        match tokio::fs::remove_dir_all(path).await {
            Ok(()) => info!("factory_reset: removed {path}"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => warn!("factory_reset: failed to remove {path}: {e}"),
        }
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    reboot(RebootParams { force: false })
}

/// Network settings
pub async fn get_local_loopback_only() -> Result<bool> {
    let config_manager = crate::config::get_config_manager();
    let config = config_manager.get().await;
    Ok(config.local_loopback_only)
}

#[derive(Deserialize)]
pub struct LocalLoopbackParams {
    pub enabled: bool,
}

pub async fn set_local_loopback_only(params: LocalLoopbackParams) -> Result<Value> {
    let config_manager = crate::config::get_config_manager();

    config_manager
        .update(|config| {
            config.local_loopback_only = params.enabled;
        })
        .await?;

    let new_state = config_manager.get().await.local_loopback_only;

    info!("Local loopback only mode set to: {}", new_state);
    Ok(serde_json::to_value(new_state)?)
}

// =====================
// Developer mode
// =====================
#[derive(Deserialize)]
pub struct DevModeParams {
    pub enabled: bool,
}

/// Return developer mode state
pub async fn get_dev_mode_state_handler() -> Result<crate::config::DevModeState> {
    let state = crate::config::get_dev_mode_state().await?;
    Ok(state)
}

/// Set developer mode state and restart/stop SSH via dropbear.sh
pub async fn set_dev_mode_state_handler(params: DevModeParams) -> Result<Value> {
    crate::config::set_dev_mode_state(params.enabled).await?;
    // Try to start/stop SSH (best-effort)
    if params.enabled {
        network::ssh::start_sshd().await?;
    } else {
        network::ssh::stop_sshd().await?;
    }
    Ok(Value::Null)
}

/// Read authorized_keys content. Returns empty string if file does not exist.
pub async fn get_ssh_key_state() -> Result<Value> {
    Ok(serde_json::to_value(network::ssh::get_ssh_key().await)?)
}

/// Write or remove authorized_keys based on input. When non-empty, ensure dir perms 0700 and file perms 0600.
pub async fn set_ssh_key_state(param: SshKeyParam) -> Result<Value> {
    let ssk_key = param.ssh_key.trim();
    network::ssh::set_ssh_key(if ssk_key.is_empty() { None } else { Some(ssk_key) }).await?;
    Ok(Value::Null)
}

pub async fn get_local_file_info(path: String) -> Result<Value> {
    let info = local_file::get_local_file_info(&path).await?;
    Ok(serde_json::to_value(info)?)
}

pub async fn delete_collected_evidence(path: String) -> Result<Value> {
    local_file::delete_collected_evidence_file(&path).await?;
    Ok(Value::Null)
}

pub async fn download_local_file(
    path: String,
    offset: u64,
    session_id: String,
) -> Result<Value> {
    let Some(session) = get_global_app_state().get_session_by_id(&session_id).await else {
        return Err(AppError::new(ErrorCode::SessionNotFound)
            .with_message(format!("Can not found session {}", session_id))
            .into());
    };

    let info = local_file::get_local_file_info(&path).await?;
    if offset > info.size {
        return Err(AppError::new(ErrorCode::FtOffsetBeyondEof)
            .with_message("offset beyond file size")
            .into());
    }

    let channel_label = format!("local_download_{}", Uuid::new_v4());
    let channel = session
        .create_data_channel(channel_label.as_str(), Some(RTCDataChannelInit::default()))
        .await?;

    let backpressure = DataChannelBackpressure::attach(&channel).await;
    // Per-channel child: on_close may cancel this without tearing down other DCs.
    let cancel = session.dc_child_token();

    let path_clone = path.clone();
    let name = info.name.clone();
    let file_size = info.size;
    let channel_clone = channel.clone();
    let bp_clone = backpressure.clone();
    let cancel_for_send = cancel.clone();

    let send_file: Box<dyn FnOnce() + Send + 'static> = Box::new(move || {
        let path = path_clone.clone();
        let name = name.clone();
        let channel = channel_clone.clone();
        let bp = bp_clone.clone();
        let cancel = cancel_for_send;
        tokio::spawn(async move {
            let length = file_size.saturating_sub(offset);
            let byte_range = if file_size == 0 {
                ByteRange { start: 0, end: 0 }
            } else {
                ByteRange { start: offset, end: file_size - 1 }
            };

            let package_count = if length == 0 {
                0
            } else {
                (length as f64 / local_file::LOCAL_FILE_CHUNK_SIZE as f64).ceil() as u64
            };

            let header = json!({
                "path": path,
                "name": name,
                "size": file_size,
                "offset": offset,
                "length": length,
                "packageCount": package_count,
                "chunkSize": local_file::LOCAL_FILE_CHUNK_SIZE,
            })
            .to_string();

            if channel.send_text(&header).await.is_err() {
                error!("Local file download failed to send header");
                return;
            }

            if length == 0 {
                let _ = channel
                    .send_text(
                        &json!({
                            "type": "file_finished",
                            "path": path,
                            "name": name,
                            "offset": offset,
                            "bytesSent": 0,
                        })
                        .to_string(),
                    )
                    .await;
                return;
            }

            let mut reader =
                match local_file::open_local_file_reader(&path, Some(byte_range)).await {
                    Ok(reader) => reader,
                    Err(e) => {
                        error!("Local file download open reader error: {:?}", e);
                        return;
                    }
                };

            let mut bytes_sent = 0u64;
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => {
                        info!("Local file download cancelled");
                        break;
                    }
                    result = bp.wait_writable(&channel) => {
                        if let Err(e) = result {
                            error!("Local file download wait writable error: {:?}", e);
                            break;
                        }
                    }
                }

                let chunk = match reader.read_next_chunk().await {
                    Ok(Some(chunk)) => chunk,
                    Ok(None) => break,
                    Err(e) => {
                        error!("Local file download read error: {:?}", e);
                        break;
                    }
                };

                let chunk_len = chunk.len() as u64;
                if channel.send(BytesMut::from(chunk.as_slice())).await.is_err() {
                    error!("Local file download send error");
                    break;
                }
                bytes_sent += chunk_len;
            }

            if let Err(e) = reader.shutdown().await {
                warn!("Local file download shutdown reader: {:?}", e);
            }

            if !cancel.is_cancelled() {
                let _ = channel
                    .send_text(
                        &json!({
                            "type": "file_finished",
                            "path": path,
                            "name": name,
                            "offset": offset,
                            "bytesSent": bytes_sent,
                        })
                        .to_string(),
                    )
                    .await;

                if bytes_sent < length {
                    warn!("Local file download incomplete: {bytes_sent} of {length} bytes");
                } else {
                    info!("Local file download finished: {bytes_sent} bytes");
                }
            }
        });
    });

    let channel_label_clone = channel_label.clone();
    let session_id_on_close = session_id.clone();
    let cancel_on_close = cancel.clone();
    let on_close = Box::new(move || {
        let channel_label = channel_label_clone.clone();
        let session_id = session_id_on_close.clone();
        cancel_on_close.cancel();
        tokio::spawn(async move {
            let Some(session) = get_global_app_state().get_session_by_id(&session_id).await
            else {
                warn!("Session {} not found", session_id);
                return;
            };
            session.remove_channel(&channel_label).await;
            info!("Local file download channel closed: {}", channel_label);
        });
    });
    // The `on_open` callback never fires for a channel created while the SCTP
    // association is already established: webrtc 0.17 invoked it immediately when
    // the channel was already `Open`, while rtc 0.20 only reports `OnOpen` for
    // channels accepted from the peer or dialed by the SCTP connected procedure.
    // Start the transfer off the channel state instead.
    spawn_dc_events(
        channel.clone(),
        DcCallbacks { on_close: Some(on_close), ..Default::default() },
        cancel.clone(),
    );

    let start_channel = channel.clone();
    let cancel_on_timeout = cancel.clone();
    let channel_label_timeout = channel_label.clone();
    let session_id_timeout = session_id.clone();
    tokio::spawn(async move {
        match wait_dc_open(&start_channel, DC_OPEN_TIMEOUT).await {
            Ok(()) => send_file(),
            Err(e) => {
                error!("Local file download channel never opened: {:?}", e);
                cancel_on_timeout.cancel();
                if let Some(session) =
                    get_global_app_state().get_session_by_id(&session_id_timeout).await
                {
                    session.remove_channel(&channel_label_timeout).await;
                }
                let _ = start_channel.close().await;
            }
        }
    });

    session.cache_channel(channel.clone()).await;
    Ok(serde_json::to_value(StartDownloadResponse { data_channel: channel_label })?)
}
