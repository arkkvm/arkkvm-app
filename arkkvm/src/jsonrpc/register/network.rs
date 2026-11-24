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
    registry.register_async("getNetworkState", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_network_state().await)?) })
    });
    registry.register_async("getNetworkSettings", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_network_settings().await)?) })
    });
    registry.register_async("setNetworkSettings", |params| {
        Box::pin(async move {
            let params: NetworkSettingsParams = serde_json::from_value(
                params.ok_or(anyhow!("Missing required parameters(NetworkSettingsParams)"))?,
            )?;
            handlers::set_network_settings(params.settings).await
        })
    });
    registry.register_async("renewDHCPLease", |_params| {
        Box::pin(async move { handlers::renew_dhcp_lease().await })
    });
    registry.register_async("getVlanSettings", |_params| {
        Box::pin(async move { handlers::get_vlan_settings().await })
    });
    registry.register_async("setVlanSettings", |params| {
        info!("setVlanSettings: {:?}", params);

        Box::pin(async move {
            let params: VlanSettingsParams = serde_json::from_value(
                params.ok_or(anyhow!("Missing required parameters(VlanSettingsParams)"))?,
            )?;
            handlers::set_vlan_settings(params.settings).await
        })
    });
    registry.register_async("renewVlanDhcpLease", |params| {
        Box::pin(async move {
            let params: RenewVlanDhcpLeaseParams = serde_json::from_value(
                params.ok_or(anyhow!("Missing required parameters(RenewVlanDhcpLeaseParams)"))?,
            )?;
            handlers::renew_vlan_dhcp_lease(&params.role).await
        })
    });
    registry.register_async("resetNetworkFactory", |_params| {
        Box::pin(async move { handlers::reset_network_factory().await })
    });
    // registry.register_no_params("getNetworkIpAddress", handlers::get_network_ip_address);
    // registry.register_typed("setNetworkIpAddress", handlers::set_network_ip_address);
    // registry.register_no_params("getDisplayState", handlers::get_display_state);

}
