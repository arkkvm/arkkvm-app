//! ip_forward RPC handlers.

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


pub async fn start_ip_forward(
    params: crate::ip_forward::StartIpForwardParams,
    session_id: String,
) -> Result<Value> {
    let Some(_session) = get_global_app_state().get_session_by_id(&session_id).await else {
        return Err(AppError::new(ErrorCode::SessionNotFound)
            .with_message(format!("Can not found session {}", session_id))
            .into());
    };
    let resp = crate::ip_forward::start(session_id, params).await?;
    Ok(serde_json::to_value(resp)?)
}

pub async fn get_usb_network_leases() -> Result<Value> {
    let usb =
        crate::services::get_usb().ok_or_else(|| {
            AppError::new(ErrorCode::UsbServiceNotInit)
                .with_message("USB service not initialized")
        })?;
    let leases = usb.get_network_adapter_leases().await?;
    let list: Vec<Value> = leases
        .into_iter()
        .map(|l| {
            json!({
                "ip": l.ip,
                "mac": l.mac,
                "hostname": l.hostname,
                "expiresInSecs": l.expires_in_secs,
            })
        })
        .collect();
    Ok(Value::Array(list))
}
