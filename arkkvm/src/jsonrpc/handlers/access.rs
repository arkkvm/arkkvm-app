//! access RPC handlers.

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


// Cloud connection state management
pub async fn get_cloud_state() -> Result<CloudState> {
    // Get real-time state from CloudManager
    let cloud_manager = CloudManager::new();
    Ok(cloud_manager.get_cloud_state().await)
}

pub async fn deregister_device() -> Result<Value> {
    // Call CloudManager to deregister device
    let cloud_manager = CloudManager::new();
    cloud_manager.deregister_device().await?;
    Ok(Value::Null)
}

#[derive(Deserialize)]
pub struct CloudStateParam {
    pub state: String,
}

pub fn set_cloud_state(param: CloudStateParam) -> Result<Value> {
    let new_state = param
        .state
        .parse::<CloudConnectionState>()
        .map_err(|e| {
            AppError::new(ErrorCode::CloudStateInvalid)
                .with_message(format!("invalid cloud state: {}", e))
        })?;
    let cell = CLOUD_STATE.get_or_init(|| RwLock::new(CloudConnectionState::NotConfigured));
    *cell.write() = new_state;
    Ok(Value::Null)
}

// Cloud URL configuration
#[derive(Deserialize)]
pub struct CloudUrlParams {
    #[serde(rename = "apiUrl")]
    pub api_url: String,
    #[serde(rename = "appUrl")]
    pub app_url: String,
}

pub async fn set_cloud_url(params: CloudUrlParams) -> Result<Value> {
    let api_url = params.api_url.trim();
    let app_url = params.app_url.trim();

    if api_url.is_empty() || app_url.is_empty() {
        return Err(AppError::new(ErrorCode::CloudUrlEmpty)
            .with_message("API URL and app URL cannot be empty")
            .into());
    }

    let api_url = Url::parse(api_url)?;
    let app_url = Url::parse(app_url)?;

    let api_url_scheme = api_url.scheme();
    let app_url_scheme = app_url.scheme();

    if (api_url_scheme != "https" && api_url_scheme != "http")
        || (app_url_scheme != "http" && app_url_scheme != "https")
    {
        return Err(AppError::new(ErrorCode::CloudUrlSchemeUnsupported)
            .with_message("unsupported url scheme")
            .into());
    }

    let api_url_origin = api_url.origin().ascii_serialization();
    let app_url_origin = app_url.origin().ascii_serialization();

    if !check_url_valid(&api_url_origin, api_url.as_str())
        || !check_url_valid(&app_url_origin, app_url.as_str())
    {
        warn!("the url is not valid: api_url_origin={}, api_url={}", api_url_origin, api_url);
        warn!("app_url_origin={}, app_url={}", app_url_origin, app_url);
        return Err(AppError::new(ErrorCode::CloudUrlNotOrigin)
            .with_message("the url is not valid")
            .into());
    }

    let cloud_manager = CloudManager::new();
    cloud_manager.set_cloud_url(&api_url_origin, &app_url_origin).await?;
    Ok(Value::Null)
}

fn check_url_valid(origin: &str, url: &str) -> bool {
    let origin_url = format!("{}/", origin);
    origin_url.as_str() == url || origin == url
}

pub async fn get_tailscale_state() -> Result<Value> {
    match plugin::get_tailscale_state().await {
        Ok(state) => Ok(serde_json::to_value(state)?),
        Err(e) => Err(AppError::new(ErrorCode::TailscaleStateFailed)
            .with_message(format!("Failed to get tailscale state: {}", e))
            .into()),
    }
}

pub async fn switch_tailscale(params: TailscaleParams) -> Result<Value> {
    plugin::switch_tailscale(params).await?;
    Ok(Value::Null)
}

pub async fn register_tailscale() -> Result<Value> {
    let result = plugin::register_tailscale().await?;
    Ok(serde_json::to_value(result)?)
}

pub async fn register_tailscale_force() -> Result<Value> {
    let result = plugin::register_tailscale_force().await?;
    Ok(serde_json::to_value(result)?)
}
