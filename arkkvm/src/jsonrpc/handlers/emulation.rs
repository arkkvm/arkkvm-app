//! emulation RPC handlers.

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


pub async fn get_microphone_emulation() -> bool {
    let manager = crate::config::get_config_manager();
    manager.get_emulation_microphone().await
}

pub async fn set_microphone_emulation(params: SettingSwitchParams) -> Result<Value> {
    info!(enabled = params.enabled, "jsonrpc set_microphone_emulation request");
    if params.enabled {
        if get_config_manager().get_ssh_forwarding_enabled().await {
            return Err(AppError::new(ErrorCode::UsbSshFwdBlocksMic)
                .with_message(
                    "ssh_forwarding_active: microphone emulation is unavailable while SSH Forwarding is on",
                )
                .into());
        }
        let devices = get_config_manager().get_usb_devices().await;
        if !devices.microphone {
            return Err(AppError::new(ErrorCode::UsbMicDeviceDisabled)
                .with_message("microphone device is not enabled")
                .into());
        }
    }

    let usb =
        crate::services::get_usb().ok_or_else(|| {
            AppError::new(ErrorCode::UsbServiceNotInit)
                .with_message("USB service not initialized")
        })?;
    if let Err(e) = usb.set_mic_process(params.enabled).await {
        error!(
            enabled = params.enabled,
            error = %e,
            "jsonrpc set_microphone_emulation set_mic_process failed"
        );
        return Err(e);
    }

    if params.enabled {
        if let Err(e) = crate::services::init_virtual_mic_service().await {
            error!(
                enabled = params.enabled,
                error = %e,
                "jsonrpc set_microphone_emulation init_virtual_mic failed"
            );
            return Err(e);
        }
    } else if let Err(e) = crate::services::uninit_virtual_mic_service().await {
        error!(
            enabled = params.enabled,
            error = %e,
            "jsonrpc set_microphone_emulation uninit_virtual_mic failed"
        );
        return Err(e);
    }

    if let Err(e) = get_config_manager().set_microphone_emulation(params.enabled).await {
        error!(
            enabled = params.enabled,
            error = %e,
            "jsonrpc set_microphone_emulation persist failed"
        );
        return Err(AppError::new(ErrorCode::UsbMicPersistFailed)
            .with_message(format!("Failed to save microphone emulation: {:?}", e))
            .into());
    }

    info!(enabled = params.enabled, "jsonrpc set_microphone_emulation success");
    Ok(Value::Null)
}

pub async fn get_camera_emulation() -> bool {
    let manager = crate::config::get_config_manager();
    manager.get_emulation_camera().await
}

pub async fn set_camera_emulation(params: SettingSwitchParams) -> Result<Value> {
    usb_mod::reboot_usb_manager_by_device(UsbDeviceType::Camera, params.enabled).await?;
    Ok(Value::Null)
}
