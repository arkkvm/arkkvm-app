#![allow(unused_imports)]
use anyhow::{Result, anyhow};
use serde_json::Value;
use tracing::info;

use crate::config::types::{UISwitch, UsbConfig, VirtualMediaItem};
use crate::hardware::usb::storage::FileTransferTarget;
use crate::jiggler::JigglerConfig;
use crate::jsonrpc::handlers::{
    self, AbsMouseReportParams, CheckMountUrlParams, CloudUrlParams, DeleteStorageFileParams,
    DevModeParams, KeyboardMacrosParams, KeyboardReportParams, LocalLoopbackParams,
    MassStorageModeParams, MountBuiltInImageParams, MountFileImgParams, MountHttpParams,
    MountStorageParams, MountWebRtcParams, RelMouseReportParams, RebootParams,
    RpcMountBuiltInImageParams, SendWOLMagicPacketParams, SetUsbDevicesParams,
    SetWakeOnLanDevicesParams, StartUploadParams, StreamQualityParams, UsbEmulationParams,
    WheelReportParams,
};
use crate::jsonrpc::registry::RpcRegistry;
use crate::module::rtc_request_params::{
    ATXPowerParams, BacklightSettingsParams, DisplayRotationParams, FileUploadParams,
    FtFileDownloadParams, LocalFileDownloadParams, NetworkSettingsParams, PathParams,
    RemoveVirtualMediaItemParams, RenewVlanDhcpLeaseParams, SettingSwitchParams, SshKeyParam,
    TailscaleParams, VersionParams, VirtualMediaListParams, VlanSettingsParams,
};

pub(crate) fn register(registry: &mut RpcRegistry) {
    // Display settings
    // registry.register_typed("setDisplayRotation", handlers::set_display_rotation);
    // registry.register_no_params("getDisplayRotation", handlers::get_display_rotation);

    // // Backlight settings
    // registry.register_typed("setBacklightSettings", handlers::set_backlight_settings);
    // registry.register_no_params("getBacklightSettings", handlers::get_backlight_settings);

    // Stream quality
    registry.register_async("getStreamQualityFactor", |_params| {
        Box::pin(async move {
            let quality_str = format!("{:.3}", handlers::get_stream_quality_factor().await);
            Ok(serde_json::from_str(quality_str.as_str())?)
        })
    });
    registry.register_async("setStreamQualityFactor", |params| {
        Box::pin(async move {
            let params: StreamQualityParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_stream_quality_factor(params).await
        })
    });
    registry.register_no_params("getAudioQuality", handlers::get_audio_quality);
    registry.register_async("setAudioQuality", |params| {
        Box::pin(async move {
            let params: StreamQualityParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_audio_quality(params).await
        })
    });

    // Audio Playback
    registry.register_async("getAudioPlayback", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_audio_playback().await)?) })
    });
    registry.register_async("setAudioPlayback", |params| {
        Box::pin(async move {
            let params: SettingSwitchParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_audio_playback(params).await
        })
    });

}
