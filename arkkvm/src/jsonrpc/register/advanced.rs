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
    // Reset configuration
    registry.register_async("resetConfig", |_params| {
        Box::pin(async move { handlers::reset_config().await })
    });
    registry.register_async("facrotyReset", |_params| {
        Box::pin(async move { handlers::factory_reset().await })
    });

    // Network settings
    registry.register_async("getLocalLoopbackOnly", |_params| {
        Box::pin(async move {
            let result = handlers::get_local_loopback_only().await?;
            Ok(serde_json::to_value(result)?)
        })
    });
    registry.register_async("setLocalLoopbackOnly", |params| {
        Box::pin(async move {
            let params: handlers::LocalLoopbackParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_local_loopback_only(params).await
        })
    });

    // SSH key management
    registry.register_async("getSSHKeyState", |_params| {
        Box::pin(async move { Ok(handlers::get_ssh_key_state().await?) })
    });
    registry.register_async("setSSHKeyState", |params| {
        Box::pin(async move {
            let params: SshKeyParam =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_ssh_key_state(params).await
        })
    });

    // Developer mode
    registry.register_async("getDevModeState", |_params| {
        Box::pin(async move {
            let result = handlers::get_dev_mode_state_handler().await?;
            Ok(serde_json::to_value(result)?)
        })
    });
    registry.register_async("setDevModeState", |params| {
        Box::pin(async move {
            let params: handlers::DevModeParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::set_dev_mode_state_handler(params).await
        })
    });

    registry.register_async("collectEvidence", |_params| {
        Box::pin(
            async move { Ok(serde_json::to_value(crate::common::log::collect_evidence().await?)?) },
        )
    });

    registry.register_async("getLocalFileInfo", |params| {
        Box::pin(async move {
            let params: PathParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::get_local_file_info(params.path).await
        })
    });

    registry.register_async_with_session("startLocalFileDownload", |params, session_id| {
        Box::pin(async move {
            let params: LocalFileDownloadParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::download_local_file(params.path, params.offset, session_id).await
        })
    });

    registry.register_async("deleteCollectedEvidence", |params| {
        Box::pin(async move {
            let params: PathParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::delete_collected_evidence(params.path).await
        })
    });
}
