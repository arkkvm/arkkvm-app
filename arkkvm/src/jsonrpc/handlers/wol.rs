//! wol RPC handlers.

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


// Wake-on-LAN management
pub async fn get_wake_on_lan_devices() -> Result<Vec<crate::config::types::WakeOnLanDevice>> {
    let mgr = get_config_manager();
    let cfg = mgr.get().await;
    Ok(cfg.wake_on_lan_devices)
}

#[derive(Deserialize)]
pub struct SetWakeOnLanDevicesParams {
    pub devices: Vec<crate::config::types::WakeOnLanDevice>,
}

pub async fn set_wake_on_lan_devices(params: SetWakeOnLanDevicesParams) -> Result<Value> {
    let mgr = get_config_manager();
    let devices = params.devices;
    mgr.update(move |cfg| {
        cfg.wake_on_lan_devices = devices;
    })
    .await?;
    info!("Wake-on-LAN devices updated");
    Ok(Value::Null)
}

#[derive(Deserialize)]
pub struct SendWOLMagicPacketParams {
    #[serde(rename = "macAddress")]
    pub mac_address: String,
    #[serde(default, rename = "broadcastAddress")]
    pub broadcast_address: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
}

pub async fn send_wol_magic_packet(params: SendWOLMagicPacketParams) -> Result<Value> {
    let mgr = get_config_manager();
    let cfg = mgr.get().await;
    let stored = cfg
        .wake_on_lan_devices
        .iter()
        .find(|d| d.mac_address.eq_ignore_ascii_case(&params.mac_address));

    let (broadcast_address, port) = crate::wol::resolve_wol_send_target(
        params.broadcast_address.as_deref(),
        params.port,
        stored.map(|d| d.broadcast_address.as_str()),
        stored.map(|d| d.port),
    );

    crate::wol::send_magic_packet(&params.mac_address, &broadcast_address, port).await?;
    Ok(Value::Null)
}
