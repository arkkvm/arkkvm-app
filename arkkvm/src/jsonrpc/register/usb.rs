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
    // USB device management
    // registry.register_no_params("getUsbDevices", handlers::get_usb_devices);
    registry.register_async("getUsbEmulationState", |_params| {
        Box::pin(
            async move { Ok(serde_json::to_value(handlers::get_usb_emulation_state().await?)?) },
        )
    });
    registry.register_async("setUsbEmulationState", |params| {
        Box::pin(async move {
            let params: UsbEmulationParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_usb_emulation_state(params).await
        })
    });

    registry.register_async("getUsbDevices", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_usb_devices().await)?) })
    });
    registry.register_async("setUsbDevices", |params| {
        Box::pin(async move {
            let raw = params.ok_or(anyhow!("Missing required parameters"))?;
            let inner = raw.get("params").cloned().unwrap_or(raw);
            let params: handlers::SetUsbDevicesParams = serde_json::from_value(inner)?;
            handlers::set_usb_devices(params).await
        })
    });

    registry.register_async("getUsbConfig", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_usb_config().await?)?) })
    });
    registry.register_async("setUsbConfig", |params| {
        Box::pin(async move {
            let raw = params.ok_or(anyhow!("Missing required parameters"))?;
            let inner = raw.get("params").cloned().unwrap_or(raw);
            info!("Setting USB config: {:?}", &inner);
            let usb_config: UsbConfig = serde_json::from_value(inner)?;
            handlers::set_usb_config(usb_config).await
        })
    });

    registry.register_async("getUsbFullSpeed", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_usb_full_speed().await)?) })
    });
    registry.register_async("setUsbFullSpeed", |params| {
        Box::pin(async move {
            let params: SettingSwitchParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_usb_full_speed(params).await
        })
    });

    // USB state & keyboard LED
    registry.register_no_params("getUSBState", handlers::get_usb_state);
    registry.register_no_params("getKeyboardLedState", handlers::get_keyboard_led_state);
}
