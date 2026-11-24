//! Default RPC handler implementations.

mod types;

mod access;
mod advanced;
mod av_quality;
mod basic;
mod emulation;
mod hid;
mod ip_forward;
mod keyboard;
mod mcp_ssh;
mod network;
mod ota;
mod power_gui;
mod serial;
mod storage_ft;
mod ui_jiggler;
mod usb;
mod virtual_media;
mod wol;

pub use access::*;
pub use advanced::*;
pub use av_quality::*;
pub use basic::*;
pub use emulation::*;
pub use hid::*;
pub use ip_forward::*;
pub use keyboard::*;
pub use mcp_ssh::*;
pub use network::*;
pub use ota::*;
pub use power_gui::*;
pub use serial::*;
pub use storage_ft::*;
pub use ui_jiggler::*;
pub use usb::*;
pub use virtual_media::*;
pub use wol::*;
