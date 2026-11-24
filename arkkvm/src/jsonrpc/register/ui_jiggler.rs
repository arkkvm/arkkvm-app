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
    // File Transfer
    registry.register_async("getFileTransfer", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_file_transfer().await)?) })
    });
    registry.register_async("setFileTransfer", |params| {
        Box::pin(async move {
            let params: SettingSwitchParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_file_transfer(params).await
        })
    });
    registry.register_async("repairFileTransfer", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::repair_file_transfer().await?)?) })
    });
    registry.register_async("formatFileTransfer", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::format_file_transfer().await?)?) })
    });

    registry.register_async("getUiSwitch", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_ui_switch().await)?) })
    });
    registry.register_async("setUiSwitch", |params| {
        Box::pin(async move {
            let params: UISwitch =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_ui_switch(params).await
        })
    });

    registry.register_no_params("getJigglerState", handlers::get_jiggler_state);
    registry.register_async("setJigglerState", |params| {
        Box::pin(async move {
            let params: SettingSwitchParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_jiggler_state(params).await
        })
    });

    registry.register_async("getJigglerConfig", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_jiggler_config().await?)?) })
    });
    registry.register_async("setJigglerConfig", |params| {
        Box::pin(async move {
            let params: JigglerConfig =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_jiggler_config(params).await
        })
    });

    registry.register_async("getDevChannelState", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_dev_channel_state().await)?) })
    });
    registry.register_async("setDevChannelState", |params| {
        Box::pin(async move {
            let params: SettingSwitchParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_dev_channel_state(params).await
        })
    });

    // File transfer State
    registry.register_async("getFileTransferState", |_params| {
        Box::pin(
            async move { Ok(serde_json::to_value(handlers::get_file_transfer_state().await?)?) },
        )
    });

}
