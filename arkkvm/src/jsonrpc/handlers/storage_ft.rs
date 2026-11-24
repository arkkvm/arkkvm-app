//! storage_ft RPC handlers.

#![allow(unused_imports)]

use std::sync::OnceLock;

use anyhow::Result;
use bytes::BytesMut;

use crate::error::{AppError, ErrorCode};
use crate::hardware::atx::ATXPowerAction;
use parking_lot::{Mutex, RwLock};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Duration;
use tracing::{debug, error, info, warn};
use uuid::Uuid;
use webrtc::data_channel::RTCDataChannelInit;

use crate::cloud::types::{CloudConnectionState, CloudState};
use crate::cloud::CloudManager;
use crate::config::get_config_manager;
use crate::config::types::{NetworkConfig, UISwitch, UsbConfig, VirtualMediaItem};
use crate::hardware::hdmi::edid;
use crate::hardware::usb::KeyboardState as HidKeyboardState;
use crate::hardware::usb as usb_mod;
use crate::hardware::usb::UsbDeviceType;
use crate::hardware::usb::storage::{
    self as storage_mod, FileTransferState, FileTransferTarget,
};
use crate::jiggler::JigglerConfig;
use crate::module::rtc_request_params::{
    ATXPowerParams, LocalFileDownloadParams, SettingSwitchParams, SshKeyParam, TailscaleParams,
    VirtualMediaListParams,
};
use crate::module::rtc_response_params::{GuiSettingsResponse, StartDownloadResponse};
use crate::network::{self, NetworkInterfaceState, RpcIPv6Address, RpcNetworkState};
use crate::services::gui_pipeline;
use crate::services::local_file::{self, ByteRange, DataChannelBackpressure};
use crate::web::get_global_app_state;
use crate::webrtc::{DcCallbacks, spawn_dc_events, wait_dc_open};
use crate::{audio, config, jiggler, ota, plugin, zenoh_bus};

use super::types::*;


#[derive(Deserialize)]
pub struct MountFileImgParams {
    pub target: FileTransferTarget,
}

pub async fn mount_kvm_with_file_img() -> Result<Value> {
    storage_mod::load_with_file_img().await?;
    Ok(Value::Null)
}

pub async fn mount_usb_with_file_img() -> Result<Value> {
    storage_mod::mount_with_file_img().await?;
    Ok(Value::Null)
}

pub async fn unmount_file_img() -> Result<Value> {
    storage_mod::unmount_file_img().await?;
    Ok(Value::Null)
}

pub async fn get_ft_file_system_info() -> Result<Value> {
    let info = storage_mod::fs_info_with_file_img().await?;
    Ok(serde_json::to_value(info).expect("FT file system info serialization failed"))
}

pub async fn get_ft_file_list(path: String) -> Result<Value> {
    let list = storage_mod::list_with_file_img(path).await?;
    Ok(serde_json::to_value(list).expect("FT file list serialization failed"))
}

pub async fn del_ft_file(path: String) -> Result<Value> {
    storage_mod::fs_del_file_with_file_img(path).await?;
    Ok(Value::Null)
}

pub async fn del_ft_dir(path: String) -> Result<Value> {
    storage_mod::fs_del_dir_with_file_img(path).await?;
    Ok(Value::Null)
}

pub async fn create_ft_dir(path: String) -> Result<Value> {
    storage_mod::fs_create_dir_with_file_img(path).await?;
    Ok(Value::Null)
}

pub async fn create_ft_file(path: String) -> Result<Value> {
    storage_mod::fs_create_empty_file_with_file_img(path).await?;
    Ok(Value::Null)
}

pub async fn download_ft_file(
    path: String,
    name: String,
    offset: u64,
    session_id: String,
) -> Result<Value> {
    let Some(session) = get_global_app_state().get_session_by_id(&session_id).await else {
        return Err(AppError::new(ErrorCode::SessionNotFound)
            .with_message(format!("Can not found session {}", session_id))
            .into());
    };

    let file_path = format!("{}/{}", &path, &name).replace("//", "/");

    if !storage_mod::fs_file_exists(file_path.as_str()).await? {
        return Err(AppError::new(ErrorCode::FtFileNotFound)
            .with_message("file not found")
            .into());
    }

    let file_info = storage_mod::fs_get_file_info(file_path.as_str()).await?;
    let file_size = file_info.size;
    if offset > file_size {
        return Err(AppError::new(ErrorCode::FtOffsetBeyondEof)
            .with_message("offset beyond file size")
            .into());
    }

    let channel_label = format!("tf_download_{}", Uuid::new_v4().to_string());
    let channel = session
        .create_data_channel(channel_label.as_str(), Some(RTCDataChannelInit::default()))
        .await?;

    let backpressure = DataChannelBackpressure::attach(&channel).await;
    // Per-channel child: on_close may cancel this without tearing down other DCs.
    let cancel = session.dc_child_token();
    let file_path_clone = file_path.clone();
    let path_clone = path.clone();
    let name_clone = name.clone();
    let file_size_clone = file_size;
    let offset_clone = offset;
    let channel_clone = channel.clone();
    let bp_clone = backpressure.clone();
    let cancel_for_send = cancel.clone();
    info!("add open Listener on download task channel: {}", &channel_label);
    let send_file: Box<dyn FnOnce() + Send + 'static> = Box::new(move || {
        let file_path = file_path_clone.clone();
        let path = path_clone.clone();
        let name = name_clone.clone();
        let channel = channel_clone.clone();
        let bp = bp_clone.clone();
        let cancel = cancel_for_send;
        tokio::spawn(async move {
            info!("FT Download task loop started");

            let mut reader = match storage_mod::fs_download_file(file_path.as_str()).await {
                Ok(reader) => reader,
                Err(e) => {
                    error!("FT Download create reader error: {:?}", e);
                    return;
                }
            };

            if offset_clone > 0 {
                if let Err(e) = reader.skip_bytes(offset_clone).await {
                    error!("FT Download seek offset error: {:?}", e);
                    return;
                }
            }

            let length = file_size_clone.saturating_sub(offset_clone);
            let package_count = if length == 0 {
                0
            } else {
                (length as f64 / reader.chunk_size() as f64).ceil() as u64
            };

            let info = json!({
                "path": &path,
                "name": &name,
                "size": file_size_clone,
                "offset": offset_clone,
                "length": length,
                "packageCount": package_count,
                "chunkSize": reader.chunk_size(),
            })
            .to_string();

            if channel.send_text(&info).await.is_err() {
                error!("FT Download failed to send header");
                return;
            }

            if length == 0 {
                let _ = channel
                    .send_text(
                        &json!({
                            "type": "file_finished",
                            "path": &path,
                            "name": &name,
                            "offset": offset_clone,
                            "bytesSent": 0
                        })
                        .to_string(),
                    )
                    .await;
                return;
            }

            let mut bytes_sent = 0u64;
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => {
                        info!("FT Download cancelled");
                        break;
                    }
                    result = bp.wait_writable(&channel) => {
                        if let Err(e) = result {
                            error!("FT Download wait writable error: {:?}", e);
                            break;
                        }
                    }
                }
                let data = match reader.read_next_chunk().await {
                    Ok(Some(data)) => data,
                    Ok(None) => {
                        info!("FT Download read next chunk finished");
                        break;
                    }
                    Err(e) => {
                        error!("FT Download read next chunk error: {:?}", e);
                        break;
                    }
                };
                let chunk_len = data.len() as u64;
                if channel.send(BytesMut::from(data.as_slice())).await.is_err() {
                    error!("FT Download send chunk error");
                    break;
                }
                bytes_sent += chunk_len;
            }

            if !cancel.is_cancelled() {
                channel
                    .send_text(
                        &json!({
                            "type": "file_finished",
                            "path": &path,
                            "name": &name,
                            "offset": offset_clone,
                            "bytesSent": bytes_sent
                        })
                        .to_string(),
                    )
                    .await
                    .ok();
            }
            if let Err(e) = reader.shutdown().await {
                warn!("Failed to shutdown reader: {:?}", e);
            }
            let label = channel.label().await.unwrap_or_default();
            info!("Download task finished channel: {}", label);
        });
    });

    let channel_label_clone = channel_label.clone();
    let session_id_on_close = session_id.clone();
    let cancel_on_close = cancel.clone();
    let on_close = Box::new(move || {
        let channel_label = channel_label_clone.clone();
        let session_id = session_id_on_close.clone();
        cancel_on_close.cancel();
        tokio::spawn(async move {
            let Some(session) = get_global_app_state().get_session_by_id(&session_id).await
            else {
                warn!("Session {} not found", session_id);
                return;
            };
            session.remove_channel(&channel_label).await;
            info!("Download task channel closed: {}", channel_label.as_str());
        });
    });
    spawn_dc_events(
        channel.clone(),
        DcCallbacks { on_close: Some(on_close), ..Default::default() },
        cancel.clone(),
    );

    // See `download_local_file`: `on_open` is not delivered for a channel created
    // after the SCTP association is up, so gate the transfer on the channel state.
    let start_channel = channel.clone();
    let cancel_on_timeout = cancel.clone();
    let channel_label_timeout = channel_label.clone();
    let session_id_timeout = session_id.clone();
    tokio::spawn(async move {
        match wait_dc_open(&start_channel, DC_OPEN_TIMEOUT).await {
            Ok(()) => send_file(),
            Err(e) => {
                error!("FT Download channel never opened: {:?}", e);
                cancel_on_timeout.cancel();
                if let Some(session) =
                    get_global_app_state().get_session_by_id(&session_id_timeout).await
                {
                    session.remove_channel(&channel_label_timeout).await;
                }
                let _ = start_channel.close().await;
            }
        }
    });

    info!("Cache download task channel: {}", &channel_label);
    session.cache_channel(channel.clone()).await;
    info!("Starting download task channel: {}", &channel_label);
    Ok(serde_json::to_value(StartDownloadResponse { data_channel: channel_label })?)
}

pub async fn start_ft_upload(
    path: String,
    name: String,
    size: i64,
) -> Result<StartUploadResponse> {
    let up = storage_mod::start_ft_file_upload(path, name, size).await?;
    Ok(StartUploadResponse {
        already_uploaded_bytes: up.already_uploaded_bytes,
        data_channel: up.data_channel,
    })
}

// ---------- Storage files & uploads ----------

#[derive(Serialize)]
pub struct StorageSpaceResponse {
    #[serde(rename = "bytesUsed")]
    pub bytes_used: i64,
    #[serde(rename = "bytesFree")]
    pub bytes_free: i64,
}

#[derive(Serialize)]
pub struct StorageFileInfo {
    pub filename: String,
    pub size: i64,
    #[serde(rename = "createdAt")]
    pub created_at: String,
    #[serde(rename = "totalBytes")]
    pub total_bytes: i64,
}

#[derive(Serialize)]
pub struct StorageFilesResponse {
    pub files: Vec<StorageFileInfo>,
}

#[derive(Deserialize)]
pub struct StartUploadParams {
    pub filename: String,
    pub size: i64,
}

#[derive(Serialize)]
pub struct StartUploadResponse {
    #[serde(rename = "alreadyUploadedBytes")]
    pub already_uploaded_bytes: i64,
    #[serde(rename = "dataChannel")]
    pub data_channel: String,
}

pub async fn start_storage_file_upload(
    params: StartUploadParams,
) -> Result<StartUploadResponse> {
    let up = storage_mod::start_storage_file_upload(&params.filename, params.size).await?;
    Ok(StartUploadResponse {
        already_uploaded_bytes: up.already_uploaded_bytes,
        data_channel: up.data_channel,
    })
}

// List storage files
pub async fn list_storage_files() -> Result<StorageFilesResponse> {
    let list = storage_mod::list_storage_files().await?;
    let files = list
        .files
        .into_iter()
        .map(|e| StorageFileInfo {
            filename: e.filename,
            size: e.size,
            created_at: e.created_at,
            total_bytes: e.total_bytes,
        })
        .collect();
    Ok(StorageFilesResponse { files })
}

#[derive(Deserialize)]
pub struct DeleteStorageFileParams {
    pub filename: String,
}

pub async fn delete_storage_file(params: DeleteStorageFileParams) -> Result<Value> {
    storage_mod::delete_storage_file(&params.filename).await?;
    Ok(Value::Null)
}

// Disk space
pub async fn get_storage_space() -> Result<StorageSpaceResponse> {
    let s = storage_mod::get_storage_space().await?;
    Ok(StorageSpaceResponse { bytes_used: s.bytes_used, bytes_free: s.bytes_free })
}

pub async fn get_storage_details() -> Result<Value> {
    let d = storage_mod::get_storage_details().await?;
    Ok(serde_json::to_value(d).expect("StorageDetails serialization failed"))
}

pub async fn clear_storage_logs() -> Result<Value> {
    storage_mod::clear_storage_logs().await?;
    Ok(Value::Null)
}

pub async fn clear_storage_images() -> Result<Value> {
    storage_mod::clear_storage_images().await?;
    Ok(Value::Null)
}

pub async fn get_ft_storage_details() -> Result<Value> {
    let d = storage_mod::get_ft_storage_details().await?;
    Ok(serde_json::to_value(d).expect("FT StorageDetails serialization failed"))
}

pub async fn clear_ft_user_files() -> Result<Value> {
    storage_mod::clear_ft_user_files().await?;
    Ok(Value::Null)
}

#[derive(Deserialize)]
pub struct MountBuiltInImageParams {
    pub filename: String,
}

pub async fn mount_built_in_image(params: MountBuiltInImageParams) -> Result<Value> {
    storage_mod::mount_built_in_image(&params.filename).await?;
    Ok(Value::Null)
}

// ---- Mass storage mode (cdrom/file) ----
#[derive(Deserialize)]
pub struct MassStorageModeParams {
    pub mode: String, // "cdrom" | "file"
}

pub async fn set_mass_storage_mode(params: MassStorageModeParams) -> Result<String> {
    let mode = params.mode.to_ascii_lowercase();
    let cdrom = match mode.as_str() {
        "cdrom" => true,
        "file" => false,
        _ => {
            return Err(AppError::new(ErrorCode::VmInvalidMode)
                .with_message(format!("invalid mode: {}", params.mode))
                .into())
        }
    };
    // "file" (disk): writable; "cdrom": read-only
    storage_mod::set_mass_storage_mode(cdrom, cdrom, storage_mod::UsbTarget::Usb0Lun0).await?;
    get_mass_storage_mode().await
}

pub async fn get_mass_storage_mode() -> Result<String> {
    let mode = storage_mod::get_vm_mode_from_sidecar().await?;
    Ok(if mode == storage_mod::VirtualMediaMode::CDROM {
        "cdrom".to_string()
    } else {
        "file".to_string()
    })
}

// ---- Check mount URL usability (HTTP) ----
#[derive(Deserialize)]
pub struct CheckMountUrlParams {
    pub url: String,
}

#[derive(Serialize)]
pub struct VirtualMediaUrlInfo {
    #[serde(rename = "Usable")]
    pub usable: bool,
    #[serde(rename = "Reason", skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(rename = "Size")]
    pub size: i64,
}

pub fn check_mount_url(params: CheckMountUrlParams) -> Result<VirtualMediaUrlInfo> {
    let r = storage_mod::check_mount_url(&params.url)?;
    Ok(VirtualMediaUrlInfo { usable: r.usable, reason: r.reason, size: r.size })
}

// ---- Alias to keep protocol compatible ----
#[derive(Deserialize)]
pub struct RpcMountBuiltInImageParams {
    pub filename: String,
}

pub async fn rpc_mount_built_in_image(params: RpcMountBuiltInImageParams) -> Result<Value> {
    mount_built_in_image(MountBuiltInImageParams { filename: params.filename }).await
}
