//! keyboard RPC handlers.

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


#[derive(Deserialize)]
pub struct KeyboardMacrosParams {
    pub macros: Vec<serde_json::Value>,
}

pub async fn get_keyboard_macros() -> Result<Vec<crate::config::KeyboardMacro>> {
    let mgr = get_config_manager();
    let cfg = mgr.get().await;
    Ok(cfg.keyboard_macros)
}

pub async fn set_keyboard_macros(params: KeyboardMacrosParams) -> Result<serde_json::Value> {
    if params.macros.is_empty() {
        return Err(AppError::new(ErrorCode::CfgMacrosMissing)
            .with_message("missing or invalid macros parameter")
            .into());
    }

    // Validate macro count limit
    if params.macros.len() > crate::config::types::MAX_MACROS_PER_DEVICE {
        return Err(AppError::new(ErrorCode::CfgMacrosTooMany)
            .with_message(format!(
                "too many macros (max {})",
                crate::config::types::MAX_MACROS_PER_DEVICE
            ))
            .into());
    }

    let mut new_macros = Vec::with_capacity(params.macros.len());
    for (i, macro_value) in params.macros.into_iter().enumerate() {
        let macro_obj: serde_json::Map<String, serde_json::Value> =
            serde_json::from_value(macro_value)
                .map_err(|e| {
                    AppError::new(ErrorCode::CfgMacroInvalid)
                        .with_message(format!("invalid macro at index {}: {}", i, e))
                })?;

        // Extract and validate fields
        let id =
            macro_obj.get("id").and_then(|v| v.as_str()).map(|s| s.to_string()).unwrap_or_else(
                || {
                    format!(
                        "macro-{}",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_nanos())
                            .unwrap_or(0)
                    )
                },
            );

        let name = macro_obj.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();

        let sort_order = macro_obj
            .get("sortOrder")
            .and_then(|v| v.as_u64())
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or((i + 1) as u32);

        // Parse steps
        let mut steps = Vec::new();
        if let Some(steps_array) = macro_obj.get("steps").and_then(|v| v.as_array()) {
            if steps_array.is_empty() {
                return Err(AppError::new(ErrorCode::CfgMacroInvalid)
                    .with_message(format!("macro at index {} must have at least one step", i))
                    .into());
            }
            for step_value in steps_array.iter() {
                let step_obj = match step_value.as_object() {
                    Some(obj) => obj,
                    None => continue,
                };

                let mut step = crate::config::KeyboardMacroStep {
                    keys: Vec::new(),
                    modifiers: Vec::new(),
                    delay: 0,
                };

                // Parse keys
                if let Some(keys_array) = step_obj.get("keys").and_then(|v| v.as_array()) {
                    for key_value in keys_array {
                        if let Some(key_str) = key_value.as_str() {
                            step.keys.push(key_str.to_string());
                        }
                    }
                }

                // Parse modifiers
                if let Some(mods_array) = step_obj.get("modifiers").and_then(|v| v.as_array()) {
                    for mod_value in mods_array {
                        if let Some(mod_str) = mod_value.as_str() {
                            step.modifiers.push(mod_str.to_string());
                        }
                    }
                }

                // Parse delay
                if let Some(delay_value) = step_obj.get("delay").and_then(|v| v.as_u64()) {
                    step.delay = delay_value as u32;
                }

                steps.push(step);
            }
        }

        let mut macro_item =
            crate::config::KeyboardMacro { id, name, steps, sort_order: Some(sort_order) };

        // Validate macro
        if let Err(e) = macro_item.validate() {
            return Err(AppError::new(ErrorCode::CfgMacroInvalid)
                .with_message(format!("invalid macro at index {}: {}", i, e))
                .into());
        }

        new_macros.push(macro_item);
    }

    // Update configuration
    let mgr = get_config_manager();
    mgr.update(|cfg| {
        cfg.keyboard_macros = new_macros;
    })
    .await?;

    Ok(serde_json::Value::Null)
}

/// Keyboard layout
pub fn get_keyboard_layout() -> Result<String> {
    let layout_mutex = KEYBOARD_LAYOUT.get_or_init(|| Mutex::new("us".to_string()));
    let layout = layout_mutex.lock().clone();
    Ok(layout)
}

#[derive(Deserialize)]
pub struct KeyboardLayoutParams {
    pub layout: String,
}

pub fn set_keyboard_layout(params: KeyboardLayoutParams) -> Result<Value> {
    // Validate layout
    const VALID_LAYOUTS: &[&str] = &["us", "uk", "de", "fr", "es", "it", "jp", "kr"];
    if !VALID_LAYOUTS.contains(&params.layout.as_str()) {
        return Err(AppError::new(ErrorCode::CfgKeyboardLayoutUnsupported)
            .with_message(format!("Unsupported keyboard layout: {}", params.layout))
            .into());
    }

    let layout_mutex = KEYBOARD_LAYOUT.get_or_init(|| Mutex::new("us".to_string()));
    *layout_mutex.lock() = params.layout.clone();

    info!("Keyboard layout set to: {}", params.layout);
    Ok(Value::Null)
}
