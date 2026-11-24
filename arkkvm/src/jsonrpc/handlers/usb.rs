//! usb RPC handlers.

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

// USB state
pub fn get_usb_state() -> Result<String> {
    let cell = USB_STATE.get_or_init(|| parking_lot::RwLock::new("unknown".to_string()));
    Ok(cell.read().clone())
}

pub fn set_usb_state(state: String) -> Result<Value> {
    let cell = USB_STATE.get_or_init(|| parking_lot::RwLock::new("unknown".to_string()));
    *cell.write() = state;
    Ok(Value::Null)
}

// Keyboard LED state
pub fn get_keyboard_led_state() -> Result<HidKeyboardState> {
    let cell =
        KEYBOARD_LED.get_or_init(|| parking_lot::RwLock::new(HidKeyboardState::default()));
    Ok(*cell.read())
}

pub fn set_keyboard_led_state(state: HidKeyboardState) -> Result<Value> {
    let cell =
        KEYBOARD_LED.get_or_init(|| parking_lot::RwLock::new(HidKeyboardState::default()));
    *cell.write() = state;
    Ok(Value::Null)
}

/// USB device management
#[derive(Serialize, Deserialize, Debug)]
pub struct UsbDevicesState {
    pub absolute_mouse: bool,
    pub relative_mouse: bool,
    pub keyboard: bool,
    pub mass_storage: bool,
    pub microphone: bool,
    #[serde(default)]
    pub network_adapter: crate::config::types::NetworkAdapter,
}

/// Frontend `setUsbDevices` payload: `{ "devices": { ... } }`
#[derive(Deserialize, Debug)]
pub struct SetUsbDevicesParams {
    pub devices: UsbDevicesState,
}

#[derive(Deserialize)]
pub struct UsbDeviceStateParams {
    pub device: String,
    pub enabled: bool,
}

/// USB emulation enabled (gadget bound to UDC in usb_devices sidecar).
pub async fn get_usb_emulation_state() -> Result<bool> {
    let usb =
        crate::services::get_usb().ok_or_else(|| {
            AppError::new(ErrorCode::UsbServiceNotInit)
                .with_message("USB service not initialized")
        })?;
    usb.get_usb_emulation_state().await
}

#[derive(Deserialize)]
pub struct UsbEmulationParams {
    pub enabled: bool,
}

pub async fn set_usb_emulation_state(params: UsbEmulationParams) -> Result<Value> {
    let usb =
        crate::services::get_usb().ok_or_else(|| {
            AppError::new(ErrorCode::UsbServiceNotInit)
                .with_message("USB service not initialized")
        })?;
    let enabled = usb.set_usb_emulation_state(params.enabled).await?;
    info!("USB emulation state set to: {}", enabled);
    Ok(Value::Null)
}

pub async fn get_usb_devices() -> UsbDevicesState {
    let manager = crate::config::get_config_manager();
    manager.get_usb_devices_state().await
}

pub async fn set_usb_devices(params: SetUsbDevicesParams) -> Result<Value> {
    let state = params.devices;
    info!(
        absolute_mouse = state.absolute_mouse,
        keyboard = state.keyboard,
        mass_storage = state.mass_storage,
        microphone = state.microphone,
        network_adapter_enable = state.network_adapter.enable,
        network_adapter_type = ?state.network_adapter.adapter_type,
        "jsonrpc set_usb_devices request"
    );
    let config = get_config_manager();
    let ssh = config.get_ssh_forwarding_enabled().await;
    if state.network_adapter.enable != ssh {
        return Err(AppError::new(ErrorCode::UsbNetworkAdapterLocked)
            .with_message(format!(
                "network_adapter_locked: USB virtual NIC is controlled by SSH Forwarding (ssh_forwarding={}, requested enable={})",
                ssh,
                state.network_adapter.enable
            ))
            .into());
    }

    let mut devices = config.get_usb_devices().await;

    devices.absolute_mouse = state.absolute_mouse;
    devices.keyboard = state.keyboard;
    devices.relative_mouse = state.relative_mouse;
    devices.mass_storage_vm = state.mass_storage;
    devices.mass_storage_ft = state.mass_storage;
    devices.microphone = state.microphone;
    devices.network_adapter = state.network_adapter;

    // Persist preference, then apply with SSH overlay (keeps mouse/mic prefs).
    config.set_usb_devices(&devices).await?;
    if let Err(e) = usb_mod::mcp_ssh::reconcile_with_ssh_overlay("set_devices").await {
        error!(error = %e, "jsonrpc set_usb_devices failed");
        return Err(e);
    }
    info!("jsonrpc set_usb_devices success");
    Ok(Value::Null)
}

pub async fn get_usb_config() -> Result<UsbConfig> {
    Ok(crate::config::get_config_manager().get_usb_config().await)
}

pub async fn set_usb_config(usb_config: UsbConfig) -> Result<Value> {
    usb_mod::reboot_usb_manager_with_reason(Some(usb_config), None, "set_config").await?;
    Ok(Value::Null)
}

pub async fn get_usb_full_speed() -> bool {
    crate::config::get_config_manager()
        .get_usb_config()
        .await
        .force_full_speed
}

pub async fn set_usb_full_speed(params: SettingSwitchParams) -> Result<Value> {
    info!(enabled = params.enabled, "jsonrpc set_usb_full_speed request");
    let mut usb_config = crate::config::get_config_manager().get_usb_config().await;
    usb_config.force_full_speed = params.enabled;
    usb_mod::reboot_usb_manager_with_reason(Some(usb_config), None, "set_full_speed").await?;
    Ok(Value::Null)
}
