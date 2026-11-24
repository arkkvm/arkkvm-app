//! power_gui RPC handlers.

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


pub async fn on_atx_power_action(params: ATXPowerParams) -> Result<Value> {
    info!("on_atx_power_action: {:?}", params);
    let session = zenoh_bus::get_session();
    match params.action {
        ATXPowerAction::PowerLong => {
            session.put("extension/atx/action/pwr-btn-long-press", "").await.unwrap();
        }
        ATXPowerAction::PowerShort => {
            session.put("extension/atx/action/pwr-btn-short-press", "").await.unwrap();
        }
        ATXPowerAction::Reset => {
            session.put("extension/atx/action/rst-btn-short-press", "").await.unwrap();
        }
    }
    Ok(Value::Null)
}

pub async fn get_gui_config() -> Result<Value> {
    let config = gui_pipeline::get_config().await?;

    Ok(serde_json::to_value(GuiSettingsResponse {
        rotation: config.orientation.into(),
        max_brightness: config.luminance,
        dim_after: config.dark_screen_time,
        off_after: config.sleep_time,
    })?)
}

pub async fn set_gui_orientation(orientation: i32) -> Result<()> {
    gui_pipeline::set_orientation(orientation).await
}

pub async fn set_gui_brightness(brightness: i32) -> Result<()> {
    gui_pipeline::set_brightness(brightness).await
}

pub async fn set_gui_sleep_time(seconds: i32) -> Result<()> {
    gui_pipeline::set_sleep_time(seconds).await
}

pub async fn set_gui_dark_screen_time(seconds: i32) -> Result<()> {
    gui_pipeline::set_dark_screen_time(seconds).await
}
