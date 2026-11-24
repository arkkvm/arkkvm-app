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
    //File Transfer mount
    registry.register_async("mountWithFileImg", |params| {
        Box::pin(async move {
            let params: MountFileImgParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            match params.target {
                FileTransferTarget::Kvm => handlers::mount_kvm_with_file_img().await,
                FileTransferTarget::RemoteUsb => handlers::mount_usb_with_file_img().await,
                _ => Err(anyhow!("Unsupported file transfer target: {:?}", params.target)),
            }
        })
    });

    //File Transfer unmount
    registry.register_async("unmountWithFileImg", |_params| {
        Box::pin(async move { handlers::unmount_file_img().await })
    });

    registry.register_async("ftFileSystemInfo", |_params| {
        Box::pin(async move { handlers::get_ft_file_system_info().await })
    });

    registry.register_async("ftListFile", |params| {
        Box::pin(async move {
            let params: PathParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::get_ft_file_list(params.path).await
        })
    });

    registry.register_async("ftDelFile", |params| {
        Box::pin(async move {
            let params: PathParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::del_ft_file(params.path).await
        })
    });

    registry.register_async("ftCreateFile", |params| {
        Box::pin(async move {
            let params: PathParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::create_ft_file(params.path).await
        })
    });

    registry.register_async("ftDelDir", |params| {
        Box::pin(async move {
            let params: PathParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::del_ft_dir(params.path).await
        })
    });

    registry.register_async("ftCreateDir", |params| {
        Box::pin(async move {
            let params: PathParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::create_ft_dir(params.path).await
        })
    });

    // startFtFsDownload / startLocalFileDownload — session_id from DataChannel initiator
    registry.register_async_with_session("startFtFsDownload", |params, session_id| {
        Box::pin(async move {
            let params: FtFileDownloadParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::download_ft_file(params.path, params.name, params.offset, session_id).await
        })
    });

    registry.register_async("startFtFsUpload", |params| {
        Box::pin(async move {
            let params: FileUploadParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            info!("startFtFsUpload: {:?}", params);
            let result = handlers::start_ft_upload(params.path, params.name, params.size).await?;
            Ok(serde_json::to_value(result)?)
        })
    });

    // Mass storage mode
    registry.register_async("setMassStorageMode", |params| {
        Box::pin(async move {
            let params: MassStorageModeParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            let result = handlers::set_mass_storage_mode(params).await?;
            Ok(serde_json::to_value(result)?)
        })
    });

    registry.register_async("getMassStorageMode", |_params| {
        Box::pin(async move {
            let result = handlers::get_mass_storage_mode().await?;
            Ok(serde_json::to_value(result)?)
        })
    });

    registry.register_typed("checkMountUrl", handlers::check_mount_url);

    registry.register_async("startStorageFileUpload", |params| {
        Box::pin(async move {
            let params: StartUploadParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            let result = handlers::start_storage_file_upload(params).await?;
            Ok(serde_json::to_value(result)?)
        })
    });

    registry.register_async("listStorageFiles", |_params| {
        Box::pin(async move {
            let result = handlers::list_storage_files().await?;
            Ok(serde_json::to_value(result)?)
        })
    });

    registry.register_async("deleteStorageFile", |params| {
        Box::pin(async move {
            let params: DeleteStorageFileParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::delete_storage_file(params).await
        })
    });

    registry.register_async("getStorageSpace", |_params| {
        Box::pin(async move {
            let result = handlers::get_storage_space().await?;
            Ok(serde_json::to_value(result)?)
        })
    });

    registry.register_async("getStorageDetails", |_params| {
        Box::pin(async move { handlers::get_storage_details().await })
    });

    registry.register_async("clearStorageLogs", |_params| {
        Box::pin(async move { handlers::clear_storage_logs().await })
    });

    registry.register_async("clearStorageImages", |_params| {
        Box::pin(async move { handlers::clear_storage_images().await })
    });

    registry.register_async("getFtStorageDetails", |_params| {
        Box::pin(async move { handlers::get_ft_storage_details().await })
    });

    registry.register_async("clearFtUserFiles", |_params| {
        Box::pin(async move { handlers::clear_ft_user_files().await })
    });

    registry.register_async("mountBuiltInImage", |params| {
        Box::pin(async move {
            let params: MountBuiltInImageParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::mount_built_in_image(params).await
        })
    });

    registry.register_async("rpcMountBuiltInImage", |params| {
        Box::pin(async move {
            let params: RpcMountBuiltInImageParams =
                serde_json::from_value(params.ok_or(anyhow!("Missing required parameters"))?)?;
            handlers::rpc_mount_built_in_image(params).await
        })
    });

}
