//! Domain registration for the default RPC registry.

#![allow(unused_imports)]

mod basic;
mod serial;
mod av_quality;
mod ota;
mod usb;
mod hid_input;
mod control_lease;
mod keyboard;
mod emulation;
mod ui_jiggler;
mod mcp_ssh;
mod access;
mod network;
mod wol;
mod virtual_media;
mod storage_ft;
mod advanced;
mod power_gui;
mod ip_forward;

use crate::jsonrpc::registry::RpcRegistry;

/// Create default RPC registry
pub fn create_default_registry() -> RpcRegistry {
    let mut registry = RpcRegistry::new();
    basic::register(&mut registry);
    serial::register(&mut registry);
    av_quality::register(&mut registry);
    ota::register(&mut registry);
    usb::register(&mut registry);
    hid_input::register(&mut registry);
    control_lease::register(&mut registry);
    keyboard::register(&mut registry);
    emulation::register(&mut registry);
    ui_jiggler::register(&mut registry);
    mcp_ssh::register(&mut registry);
    access::register(&mut registry);
    network::register(&mut registry);
    wol::register(&mut registry);
    virtual_media::register(&mut registry);
    storage_ft::register(&mut registry);
    advanced::register(&mut registry);
    power_gui::register(&mut registry);
    ip_forward::register(&mut registry);
    registry
}
