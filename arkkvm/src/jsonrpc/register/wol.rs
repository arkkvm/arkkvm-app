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
    // Wake-on-LAN
    registry.register_async("getWakeOnLanDevices", |_params| {
        Box::pin(async move {
            let list = handlers::get_wake_on_lan_devices().await?;
            Ok(serde_json::to_value(list)?)
        })
    });
    registry.register_async("setWakeOnLanDevices", |params| {
        Box::pin(async move {
            let raw = params.ok_or(anyhow!("Missing required parameters"))?;
            let inner = raw.get("params").ok_or_else(|| anyhow!("Missing field 'params'"))?.clone();
            let params: handlers::SetWakeOnLanDevicesParams = serde_json::from_value(inner)?;
            handlers::set_wake_on_lan_devices(params).await
        })
    });
    registry.register_async("sendWOLMagicPacket", |params| {
        Box::pin(async move {
            let params: handlers::SendWOLMagicPacketParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::send_wol_magic_packet(params).await
        })
    });

}
