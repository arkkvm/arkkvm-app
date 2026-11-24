//! virtual_media RPC handlers.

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


// =====================
// Virtual media (storage)
// =====================

#[derive(Serialize)]
pub struct VirtualMediaStateResponse {
    pub source: String,
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub size: i64,
}

pub fn get_virtual_media_state() -> Result<Option<VirtualMediaStateResponse>> {
    let s = storage_mod::get_virtual_media_state();
    let mapped = s.map(|st| VirtualMediaStateResponse {
        source: match st.source {
            storage_mod::VirtualMediaSource::WebRTC => "WebRTC".into(),
            storage_mod::VirtualMediaSource::HTTP => "HTTP".into(),
            storage_mod::VirtualMediaSource::Storage => "Storage".into(),
        },
        mode: match st.mode {
            storage_mod::VirtualMediaMode::CDROM => "CDROM".into(),
            storage_mod::VirtualMediaMode::Disk => "Disk".into(),
        },
        filename: st.filename,
        url: st.url,
        size: st.size,
    });
    Ok(mapped)
}

pub async fn get_virtual_media_list() -> Result<Option<Vec<VirtualMediaItem>>> {
    let config_manager = crate::config::get_config_manager();
    Ok(config_manager.get_virtual_media_list().await)
}

pub async fn add_virtual_media_item(params: VirtualMediaItem) -> Result<()> {
    let config_manager = crate::config::get_config_manager();
    config_manager.add_virtual_media_item(params).await
}

pub async fn remove_virtual_media_item(name: String) -> Result<()> {
    let config_manager = crate::config::get_config_manager();
    config_manager.remove_virtual_media_item(name.as_str()).await
}

pub async fn update_virtual_media_list(params: VirtualMediaListParams) -> Result<()> {
    let config_manager = crate::config::get_config_manager();
    config_manager.update_virtual_media_list(Some(params.list)).await
}

fn parse_vm_mode(mode: &str) -> Result<storage_mod::VirtualMediaMode> {
    match mode.to_ascii_uppercase().as_str() {
        "CDROM" => Ok(storage_mod::VirtualMediaMode::CDROM),
        "DISK" => Ok(storage_mod::VirtualMediaMode::Disk),
        _ => Err(AppError::new(ErrorCode::VmInvalidMode).with_message("invalid mode").into()),
    }
}

#[derive(Deserialize)]
pub struct MountHttpParams {
    pub url: String,
    pub mode: String,
}

pub async fn mount_with_http(params: MountHttpParams) -> Result<Value> {
    let mode = parse_vm_mode(&params.mode)?;
    storage_mod::mount_with_http(&params.url, mode).await?;
    Ok(Value::Null)
}

#[derive(Deserialize)]
pub struct MountWebRtcParams {
    pub filename: String,
    pub size: i64,
    pub mode: String,
}

pub async fn mount_with_webrtc(params: MountWebRtcParams) -> Result<Value> {
    let mode = parse_vm_mode(&params.mode)?;
    storage_mod::mount_with_webrtc(&params.filename, params.size, mode).await?;
    Ok(Value::Null)
}

#[derive(Deserialize)]
pub struct MountStorageParams {
    pub filename: String,
    pub mode: String,
}

pub async fn mount_with_storage(params: MountStorageParams) -> Result<Value> {
    let mode = parse_vm_mode(&params.mode)?;
    storage_mod::mount_with_storage(&params.filename, mode).await?;
    Ok(Value::Null)
}

pub async fn unmount_image() -> Result<Value> {
    storage_mod::unmount_image().await?;
    Ok(Value::Null)
}
