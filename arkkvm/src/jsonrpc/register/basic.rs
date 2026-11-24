#![allow(unused_imports)]
use crate::jsonrpc::handlers;
use crate::jsonrpc::registry::RpcRegistry;

pub(crate) fn register(registry: &mut RpcRegistry) {

    // Basic methods
    registry.register_no_params("ping", handlers::ping);
    registry.register_no_params("getDeviceID", handlers::get_device_id);
    registry.register_typed("reboot", handlers::reboot);

    // TODO: 51 RPC methods not implemented, mainly include:
    // - Hardware control: USB HID, video, power management
    // - Virtual media: disk mounting, storage management
    // - Network functions: DHCP, WOL, cloud services
    // - System functions: updates, developer mode

}
