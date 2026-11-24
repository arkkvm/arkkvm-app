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
    registry.register_async("getMcpEnabled", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_mcp_enabled().await)?) })
    });
    registry.register_async("setMcpEnabled", |params| {
        Box::pin(async move {
            let params: SettingSwitchParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_mcp_enabled(params).await
        })
    });
    registry.register_async("getSshForwarding", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_ssh_forwarding().await)?) })
    });
    registry.register_async("setSshForwarding", |params| {
        Box::pin(async move {
            let params: SettingSwitchParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_ssh_forwarding(params).await
        })
    });

}
