//! basic RPC handlers.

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


/// Ping handler: returns a static string to avoid per-request allocation
pub fn ping() -> Result<&'static str> {
    Ok("pong")
}

/// Get device ID
pub fn get_device_id() -> Result<String> {
    Ok(crate::hardware::hw::get_device_id())
}

/// Reboot system
#[derive(Deserialize)]
pub struct RebootParams {
    #[serde(default)]
    pub force: bool,
}

pub fn reboot(params: RebootParams) -> Result<Value> {
    info!("Reboot requested, force: {}", params.force);

    let mut cmd = std::process::Command::new("reboot");
    if params.force {
        cmd.arg("-f");
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());

    match crate::process_spawn::spawn_std(cmd) {
        Ok(_) => {
            tokio::spawn(async {
                tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
                std::process::exit(0);
            });
            Ok(Value::Null)
        }
        Err(e) => Err(AppError::new(ErrorCode::CfgRebootFailed)
            .with_message(format!("Failed to execute reboot command: {}", e))
            .into()),
    }
}
