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
    // Auto update
    registry.register_async("getAutoUpdateState", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_auto_update_state().await)?) })
    });
    registry.register_async("setAutoUpdateState", |params| {
        Box::pin(async move {
            let params: SettingSwitchParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            Ok(serde_json::to_value(handlers::set_auto_update_state(params).await?)?)
        })
    });

    // EDID management
    registry.register_no_params("getDefaultEDID", handlers::get_default_edid);
    registry.register_async("getEDID", |_params| {
        Box::pin(async move { Ok(serde_json::to_value(handlers::get_edid().await?)?) })
    });
    registry.register_async("setEDID", |params| {
        Box::pin(async move {
            let Some(params) = params else {
                return Err(anyhow!("Missing required parameters"));
            };

            let mut edid = params.get("edid").and_then(|v| v.as_str());
            if let Some(edid_str) = edid.as_ref() {
                if edid_str.trim().is_empty() {
                    edid = None;
                }
            }
            handlers::set_edid(edid).await
        })
    });

    registry.register_async("getCurrentVersion", |params| {
        Box::pin(async move {
            let version_params: VersionParams = if let Some(value) = params {
                serde_json::from_value(value)?
            } else {
                VersionParams::default()
            };

            let result = crate::ota::get_current_version(version_params.show_ui).await?;
            Ok(serde_json::to_value(result)?)
        })
    });
    // OTA update status
    registry.register_async("getUpdateStatus", |_params| {
        Box::pin(async move { handlers::get_update_status().await })
    });
    registry.register_async("tryUpdate", |_params| {
        Box::pin(async move { handlers::try_update().await })
    });

}
