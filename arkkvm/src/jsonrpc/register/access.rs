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
    // TLS state
    registry.register_async("getTLSState", |_params| {
        Box::pin(async move {
            let result = crate::tls::get_tls_state().await;
            Ok(serde_json::to_value(result)?)
        })
    });
    registry.register_async("setTLSState", |params| {
        Box::pin(async move {
            let raw = params.ok_or(anyhow!("Missing required parameters"))?;
            let state_val = if let Some(s) = raw.get("state") { s.clone() } else { raw };
            let state: crate::tls::TlsState = serde_json::from_value(state_val)?;
            crate::tls::set_tls_state(&state).await?;
            Ok(serde_json::Value::Null)
        })
    });
    // Cloud/network/display
    registry.register_async("getCloudState", |_params| {
        Box::pin(async move {
            let result = handlers::get_cloud_state().await?;
            Ok(serde_json::to_value(result)?)
        })
    });

    registry.register_typed("setCloudState", handlers::set_cloud_state);

    registry.register_async("deregisterDevice", |_params| {
        Box::pin(async move { handlers::deregister_device().await })
    });

    registry.register_async("setCloudUrl", |params| {
        Box::pin(async move {
            let params: CloudUrlParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_cloud_url(params).await
        })
    });

    registry.register_async("getTailscaleState", |_params| {
        Box::pin(async move { Ok(handlers::get_tailscale_state().await?) })
    });

    registry.register_async("switchTailscale", |params| {
        Box::pin(async move {
            let params: TailscaleParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            Ok(handlers::switch_tailscale(params).await?)
        })
    });

    registry.register_async("registerTailscale", |_params| {
        Box::pin(async move { Ok(handlers::register_tailscale().await?) })
    });

    registry.register_async("registerTailscaleForce", |_params| {
        Box::pin(async move { Ok(handlers::register_tailscale_force().await?) })
    });

}
