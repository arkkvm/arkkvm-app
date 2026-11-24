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
    // USB HID input
    registry.register_async("keyboardReport", |params| {
        Box::pin(async move {
            let params: KeyboardReportParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::keyboard_report(params).await
        })
    });
    registry.register_async("absMouseReport", |params| {
        Box::pin(async move {
            let params: AbsMouseReportParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::abs_mouse_report(params).await
        })
    });

    registry.register_async("relMouseReport", |params| {
        Box::pin(async move {
            let params: RelMouseReportParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::rel_mouse_report(params).await
        })
    });
    registry.register_async("wheelReport", |params| {
        Box::pin(async move {
            let params: WheelReportParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::wheel_report(params).await
        })
    });

}
