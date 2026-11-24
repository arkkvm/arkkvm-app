//! av_quality RPC handlers.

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


/// Display rotation
// #[derive(Deserialize)]
// pub struct DisplayRotationParams {
//     pub rotation: String,
// }

// #[derive(Serialize)]
// pub struct DisplayRotationResponse {
//     pub rotation: String,
// }

// pub fn set_display_rotation(params: DisplayRotationParams) -> Result<Value> {
//     match params.rotation.as_str() {
//         "0" | "90" | "180" | "270" => {
//             let rotation_mutex = DISPLAY_ROTATION.get_or_init(|| Mutex::new("0".to_string()));
//             *rotation_mutex.lock() = params.rotation.clone();
//             info!("Display rotation set to: {}", params.rotation);
//             Ok(Value::Null)
//         }
//         _ => Err(anyhow!("Invalid rotation value: {}", params.rotation)),
//     }
// }

// pub fn get_display_rotation() -> Result<DisplayRotationResponse> {
//     let rotation_mutex = DISPLAY_ROTATION.get_or_init(|| Mutex::new("0".to_string()));
//     let rotation = rotation_mutex.lock().clone();
//     Ok(DisplayRotationResponse { rotation })
// }

/// Backlight settings
// #[derive(Deserialize)]
// pub struct BacklightSettings {
//     pub max_brightness: i32,
//     pub dim_after: i32,
//     pub off_after: i32,
// }

// #[derive(Serialize)]
// pub struct BacklightSettingsResponse {
//     pub max_brightness: i32,
//     pub dim_after: i32,
//     pub off_after: i32,
// }

// pub fn set_backlight_settings(settings: BacklightSettings) -> Result<Value> {
//     if !(0..=255).contains(&settings.max_brightness) {
//         return Err(anyhow!("max_brightness must be between 0 and 255"));
//     }
//     if settings.dim_after < 0 {
//         return Err(anyhow!("dim_after must be a positive integer"));
//     }
//     if settings.off_after < 0 {
//         return Err(anyhow!("off_after must be a positive integer"));
//     }

//     // Apply backlight settings
//     if let Err(e) = std::fs::write(
//         "/sys/class/backlight/backlight/brightness",
//         settings.max_brightness.to_string(),
//     ) {
//         warn!("Failed to set brightness: {}", e);
//     }

//     info!(
//         "Backlight settings applied: brightness={}, dim_after={}, off_after={}",
//         settings.max_brightness, settings.dim_after, settings.off_after
//     );
//     Ok(Value::Null)
// }

// pub fn get_backlight_settings() -> Result<BacklightSettingsResponse> {
//     let max_brightness =
//         std::fs::read_to_string("/sys/class/backlight/backlight/max_brightness")
//             .and_then(|s| {
//                 s.trim()
//                     .parse()
//                     .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
//             })
//             .unwrap_or(255);

//     Ok(BacklightSettingsResponse { max_brightness, dim_after: 300, off_after: 600 })
// }

/// Stream quality
#[derive(Deserialize)]
pub struct StreamQualityParams {
    pub factor: f64,
}

pub fn get_audio_quality() -> Result<Value> {
    let quality_str = format!("{:.3}", crate::services::audio::get_audio_quality());
    Ok(serde_json::from_str(quality_str.as_str())?)
}

pub async fn set_audio_quality(params: StreamQualityParams) -> Result<Value> {
    crate::services::audio::update_audio_quality(params.factor as f32).await?;
    Ok(Value::Null)
}

pub async fn get_stream_quality_factor() -> f32 {
    crate::video::get_video_quality().await
}

pub async fn set_stream_quality_factor(params: StreamQualityParams) -> Result<Value> {
    info!("Stream quality factor set to: {}", params.factor);
    crate::video::update_video_quality(params.factor as f32).await?;
    Ok(Value::Null)
}

pub async fn get_audio_playback() -> bool {
    let manager = crate::config::get_config_manager();
    manager.get_emulation_audio_playback().await
}

pub async fn set_audio_playback(params: SettingSwitchParams) -> Result<Value> {
    let manager = crate::config::get_config_manager();
    match manager.set_emulation_audio_playback(params.enabled).await {
        Ok(has_changed) => {
            if !has_changed {
                return Ok(Value::Null);
            }
        }
        Err(e) => {
            return Err(AppError::new(ErrorCode::AudioPlaybackSetFailed)
                .with_message(format!("Failed to set audio playback: {:?}", e))
                .into());
        }
    }

    if params.enabled {
        tokio::time::sleep(Duration::from_millis(100)).await;
        audio::start_native_audio().await?;
    } else {
        audio::stop_native_audio().await;
    }
    Ok(Value::Null)
}
