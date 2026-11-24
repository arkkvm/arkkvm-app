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
    // Virtual media (storage) RPCs
    registry.register_no_params("getVirtualMediaState", handlers::get_virtual_media_state);

    registry.register_async("getVirtualMediaList", |_params| {
        Box::pin(
            async move { Ok(serde_json::to_value(handlers::get_virtual_media_list().await?)?) },
        )
    });
    registry.register_async("addVirtualMediaItem", |params| {
        Box::pin(async move {
            let params: VirtualMediaItem =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::add_virtual_media_item(params).await?;
            Ok(Value::Null)
        })
    });
    registry.register_async("removeVirtualMediaItem", |params| {
        Box::pin(async move {
            let params: RemoveVirtualMediaItemParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::remove_virtual_media_item(params.name).await?;
            Ok(Value::Null)
        })
    });
    registry.register_async("updateVirtualMediaList", |params| {
        Box::pin(async move {
            let params: VirtualMediaListParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::update_virtual_media_list(params).await?;
            Ok(Value::Null)
        })
    });

    // Video state
    registry.register_async("getVideoState", |_params| {
        Box::pin(async move {
            let result = handlers::get_video_state().await?;
            Ok(serde_json::to_value(result)?)
        })
    });

    registry.register_async("mountWithHTTP", |params| {
        Box::pin(async move {
            let params: MountHttpParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::mount_with_http(params).await
        })
    });

    registry.register_async("mountWithWebRTC", |params| {
        Box::pin(async move {
            let params: MountWebRtcParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::mount_with_webrtc(params).await
        })
    });

    registry.register_async("mountWithStorage", |params| {
        Box::pin(async move {
            let params: MountStorageParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::mount_with_storage(params).await
        })
    });

    registry.register_async("unmountImage", |_params| {
        Box::pin(async move { handlers::unmount_image().await })
    });

    registry.register_async("useMediaSuccess", |params| {
        Box::pin(async move {
            info!("jsonrpc useMediaSuccess: {:?}", params);
            Ok(Value::Null)
        })
    });

}
