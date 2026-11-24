//! mcp_ssh RPC handlers.

#![allow(unused_imports)]

use std::sync::OnceLock;

use anyhow::{Result, anyhow};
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


pub async fn get_mcp_enabled() -> bool {
    get_config_manager().get_mcp_enabled().await
}

pub async fn set_mcp_enabled(params: SettingSwitchParams) -> Result<Value> {
    info!(enabled = params.enabled, "jsonrpc set_mcp_enabled");
    usb_mod::mcp_ssh::set_mcp_enabled(params.enabled).await?;
    Ok(Value::Null)
}

pub async fn get_ssh_forwarding() -> bool {
    get_config_manager().get_ssh_forwarding_enabled().await
}

pub async fn set_ssh_forwarding(params: SettingSwitchParams) -> Result<Value> {
    info!(enabled = params.enabled, "jsonrpc set_ssh_forwarding");
    usb_mod::mcp_ssh::set_ssh_forwarding(params.enabled).await?;
    Ok(Value::Null)
}
