//! ui_jiggler RPC handlers.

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


pub async fn get_file_transfer() -> bool {
    let manager = crate::config::get_config_manager();
    manager.get_emulation_file_transfer().await
}

pub async fn set_file_transfer(params: SettingSwitchParams) -> Result<Value> {
    if !params.enabled
        && storage_mod::get_file_transfer_state().await?.target == FileTransferTarget::RemoteUsb
    {
        // If RemoteUsb FT is active, unmount first then disable switch.
        storage_mod::unmount_file_img().await?;
    }

    usb_mod::reboot_usb_manager_by_device(UsbDeviceType::MassStorageFt, params.enabled).await?;
    Ok(Value::Null)
}

pub async fn repair_file_transfer() -> Result<Value> {
    storage_mod::repair_file_transfer().await?;
    Ok(Value::Null)
}

pub async fn format_file_transfer() -> Result<Value> {
    storage_mod::format_file_transfer().await?;
    Ok(Value::Null)
}

pub async fn get_ui_switch() -> UISwitch {
    let manager = crate::config::get_config_manager();
    manager.get().await.ui_switch.clone()
}

pub async fn set_ui_switch(params: UISwitch) -> Result<Value> {
    let manager = crate::config::get_config_manager();
    manager
        .update(|config| {
            if config.ui_switch != params {
                config.ui_switch = params;
            }
        })
        .await?;
    Ok(Value::Null)
}

pub fn get_jiggler_state() -> Result<bool> {
    jiggler::get_jiggler_enabled()
}

pub async fn set_jiggler_state(params: SettingSwitchParams) -> Result<Value> {
    jiggler::set_jigglers(params.enabled).await?;
    Ok(Value::Null)
}

pub async fn get_jiggler_config() -> Result<JigglerConfig> {
    jiggler::get_jiggler_config().await
}

pub async fn set_jiggler_config(config: JigglerConfig) -> Result<Value> {
    jiggler::set_jiggler_config(config).await?;
    Ok(Value::Null)
}

pub async fn get_dev_channel_state() -> bool {
    let manager = crate::config::get_config_manager();
    manager.get_dev_channel_state().await
}

pub async fn set_dev_channel_state(params: SettingSwitchParams) -> Result<Value> {
    let manager = crate::config::get_config_manager();
    if let Err(e) = manager.set_dev_channel_state(params.enabled).await {
        return Err(AppError::new(ErrorCode::DevChannelSetFailed)
            .with_message(format!("Failed to set dev channel state: {:?}", e))
            .into());
    }
    Ok(Value::Null)
}

pub async fn get_file_transfer_state() -> Result<FileTransferState> {
    storage_mod::get_file_transfer_state().await
}
