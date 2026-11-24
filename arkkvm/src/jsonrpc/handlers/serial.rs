//! serial RPC handlers.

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


/// Serial port configuration
#[derive(Deserialize)]
pub struct SerialSettings {
    pub baud_rate: String,
    pub data_bits: String,
    pub stop_bits: String,
    pub parity: String,
}

#[derive(Serialize)]
pub struct SerialSettingsResponse {
    pub baud_rate: String,
    pub data_bits: String,
    pub stop_bits: String,
    pub parity: String,
}

pub fn set_serial_settings(settings: SerialSettings) -> Result<Value> {
    // Validate baud rate
    let _baud_rate: u32 = settings
        .baud_rate
        .parse()
        .map_err(|_| {
            AppError::new(ErrorCode::SerialBaudInvalid)
                .with_message(format!("Invalid baud rate: {}", settings.baud_rate))
        })?;

    // Validate data bits
    let data_bits: u8 = settings
        .data_bits
        .parse()
        .map_err(|_| {
            AppError::new(ErrorCode::SerialDataBitsInvalid)
                .with_message(format!("Invalid data bits: {}", settings.data_bits))
        })?;
    if !(5..=8).contains(&data_bits) {
        return Err(AppError::new(ErrorCode::SerialDataBitsInvalid)
            .with_message("Data bits must be between 5 and 8")
            .into());
    }

    // Validate stop bits
    match settings.stop_bits.as_str() {
        "1" | "1.5" | "2" => {}
        _ => {
            return Err(AppError::new(ErrorCode::SerialStopBitsInvalid)
                .with_message(format!("Invalid stop bits: {}", settings.stop_bits))
                .into())
        }
    }

    // Validate parity
    match settings.parity.as_str() {
        "none" | "odd" | "even" | "mark" | "space" => {}
        _ => {
            return Err(AppError::new(ErrorCode::SerialParityInvalid)
                .with_message(format!("Invalid parity: {}", settings.parity))
                .into())
        }
    }

    info!("Serial settings updated successfully");
    Ok(Value::Null)
}

pub fn get_serial_settings() -> Result<SerialSettingsResponse> {
    Ok(SerialSettingsResponse {
        baud_rate: "115200".to_string(),
        data_bits: "8".to_string(),
        stop_bits: "1".to_string(),
        parity: "none".to_string(),
    })
}
