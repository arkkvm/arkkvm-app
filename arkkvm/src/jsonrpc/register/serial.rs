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
    // Serial settings
    registry.register_typed("setSerialSettings", handlers::set_serial_settings);
    registry.register_no_params("getSerialSettings", handlers::get_serial_settings);

}
