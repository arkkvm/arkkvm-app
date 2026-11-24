//! network RPC handlers.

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


// Network IPv4 address (skeleton)
// pub fn get_network_ip_address() -> Result<String> {
//     let cell = NETWORK_IP.get_or_init(|| RwLock::new(String::new()));
//     Ok(cell.read().clone())
// }

// pub fn set_network_ip_address(param: NetworkIpParam) -> Result<Value> {
//     let cell = NETWORK_IP.get_or_init(|| RwLock::new(String::new()));
//     *cell.write() = param.ip;
//     Ok(Value::Null)
// }

pub async fn get_network_state() -> RpcNetworkState {
    NetworkInterfaceState::get_instance().rpc_get_network_state().await
}

pub async fn get_ipv6_addresses() -> Vec<RpcIPv6Address> {
    NetworkInterfaceState::get_instance().get_ipv6_addresses().await
}

pub async fn get_network_settings() -> NetworkConfig {
    network::settings::get_network_settings().await
}

pub async fn set_network_settings(settings: NetworkConfig) -> Result<Value> {
    network::settings::set_network_settings(settings).await?;
    Ok(Value::Null)
}

pub async fn renew_dhcp_lease() -> Result<Value> {
    NetworkInterfaceState::get_instance().renew_dhcp_lease().await?;
    Ok(Value::Null)
}

pub async fn get_vlan_settings() -> Result<Value> {
    let response = network::vlan::get_vlan_settings_response().await?;
    Ok(serde_json::to_value(response)?)
}

pub async fn set_vlan_settings(settings: crate::config::types::VlanSettings) -> Result<Value> {
    let response = network::vlan::set_vlan_settings(settings).await?;
    Ok(serde_json::to_value(response)?)
}

pub async fn renew_vlan_dhcp_lease(role: &str) -> Result<Value> {
    network::vlan::renew_vlan_dhcp_lease(role).await?;
    Ok(Value::Null)
}

pub async fn reset_network_factory() -> Result<Value> {
    network::settings::reset_network_to_factory().await?;
    Ok(Value::Null)
}
