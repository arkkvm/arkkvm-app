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
    registry.register_async("setATXPowerAction", |params| {
        Box::pin(async move {
            let params: ATXPowerParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::on_atx_power_action(params).await?;
            Ok(Value::Null)
        })
    });

    registry.register_async("getGuiSettings", |_params| {
        Box::pin(async move { Ok(handlers::get_gui_config().await?) })
    });

    registry.register_async("setDisplayRotation", |params| {
        Box::pin(async move {
            let params: DisplayRotationParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_gui_orientation(params.rotation.into()).await?;
            Ok(Value::Null)
        })
    });

    registry.register_async("setBacklightSettings", |params| {
        Box::pin(async move {
            let params: BacklightSettingsParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_gui_brightness(params.max_brightness).await?;
            handlers::set_gui_dark_screen_time(params.dim_after).await?;
            handlers::set_gui_sleep_time(params.off_after).await?;
            Ok(Value::Null)
        })
    });

}
