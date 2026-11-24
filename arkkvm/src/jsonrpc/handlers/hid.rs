//! hid RPC handlers.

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


// Composite display state for frontend convenience
// #[derive(Serialize)]
// pub struct DisplayState {
//     pub ip: String,
//     pub usb_connected: bool,
//     pub cloud_state: String,
//     pub keyboard_led: HidKeyboardState,
// }

// pub fn get_display_state() -> Result<DisplayState> {
//     let ip = get_network_ip_address().unwrap_or_default();
//     let usb_connected = get_usb_state().unwrap_or_default() == "configured";
//     let cloud_manager = CloudManager::new();
//     let cloud_state = cloud_manager.get_state().as_str().to_string();
//     let keyboard_led = get_keyboard_led_state().unwrap_or_default();
//     Ok(DisplayState { ip, usb_connected, cloud_state, keyboard_led })
// }

// ---- USB HID input handlers (keyboard/mouse) ----
#[derive(Deserialize)]
pub struct KeyboardReportParams {
    pub modifier: u8,
    pub keys: Vec<u8>,
}

pub async fn keyboard_report(params: KeyboardReportParams) -> Result<Value> {
    let usb =
        crate::services::get_usb().ok_or_else(|| {
            AppError::new(ErrorCode::UsbServiceNotInit)
                .with_message("USB service not initialized")
        })?;
    usb.key_put_keyboard(crate::proto::v1::KeyboardReportParams {
        modifier: params.modifier as u32,
        keys: params.keys,
    })
    .await?;
    Ok(Value::Null)
}

#[derive(Deserialize)]
pub struct AbsMouseReportParams {
    pub x: i32,
    pub y: i32,
    pub buttons: u8,
}

pub async fn abs_mouse_report(params: AbsMouseReportParams) -> Result<Value> {
    let usb =
        crate::services::get_usb().ok_or_else(|| {
            AppError::new(ErrorCode::UsbServiceNotInit)
                .with_message("USB service not initialized")
        })?;
    usb.key_put_absmouse(crate::proto::v1::AbsMouseReportParams {
        x: params.x,
        y: params.y,
        buttons: params.buttons as u32,
        by_user: true,
    })
    .await?;
    Ok(Value::Null)
}

#[derive(Deserialize)]
pub struct RelMouseReportParams {
    pub dx: i8,
    pub dy: i8,
    pub buttons: u8,
}

pub async fn rel_mouse_report(params: RelMouseReportParams) -> Result<Value> {
    let usb =
        crate::services::get_usb().ok_or_else(|| {
            AppError::new(ErrorCode::UsbServiceNotInit)
                .with_message("USB service not initialized")
        })?;
    usb.key_put_relmouse(crate::proto::v1::RelMouseReportParams {
        dx: params.dx as i32,
        dy: params.dy as i32,
        buttons: params.buttons as u32,
        by_user: true,
    })
    .await?;
    Ok(Value::Null)
}

#[derive(Deserialize)]
pub struct WheelReportParams {
    #[serde(rename = "wheelY")]
    pub wheel_y: i8,
    #[serde(rename = "wheelX", default)]
    pub wheel_x: i8,
}

pub async fn wheel_report(params: WheelReportParams) -> Result<Value> {
    let usb =
        crate::services::get_usb().ok_or_else(|| {
            AppError::new(ErrorCode::UsbServiceNotInit)
                .with_message("USB service not initialized")
        })?;
    usb.key_put_wheel(crate::proto::v1::WheelReportParams {
        wheel_y: params.wheel_y as u32,
        wheel_x: params.wheel_x as u32,
    })
    .await?;
    Ok(Value::Null)
}
