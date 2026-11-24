//! ota RPC handlers.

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


/// Auto update
pub async fn get_auto_update_state() -> bool {
    ota::get_auto_update().await
}

pub async fn set_auto_update_state(params: SettingSwitchParams) -> Result<Value> {
    ota::set_auto_update(params.enabled).await?;
    Ok(Value::Null)
}

pub async fn get_video_state() -> Result<crate::video::VideoInputState> {
    Ok(crate::video::get_video_state().await)
}

pub async fn get_update_status() -> Result<Value> {
    Ok(serde_json::to_value(ota::check_update(true).await?)?)
}

pub async fn try_update() -> Result<Value> {
    Ok(serde_json::to_value(ota::try_update_by_user().await?)?)
}

pub fn get_default_edid() -> Result<String> {
    Ok(edid::get_default_edid_str())
}

pub async fn get_edid() -> Result<String> {
    edid::get_edid_str().await
}

pub async fn set_edid(edid: Option<&str>) -> Result<Value> {
    edid::update_edid(edid).await?;
    Ok(Value::Null)
}
