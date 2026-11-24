//! Shared handler state and constants.

use std::sync::OnceLock;

use parking_lot::{Mutex, RwLock};
use tokio::time::Duration;

use crate::cloud::types::CloudConnectionState;
use crate::hardware::usb::KeyboardState as HidKeyboardState;

pub(crate) const DC_OPEN_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) static USB_STATE: once_cell::sync::OnceCell<RwLock<String>> = once_cell::sync::OnceCell::new();
pub(crate) static KEYBOARD_LED: once_cell::sync::OnceCell<RwLock<HidKeyboardState>> =
    once_cell::sync::OnceCell::new();
pub(crate) static CLOUD_STATE: once_cell::sync::OnceCell<RwLock<CloudConnectionState>> =
    once_cell::sync::OnceCell::new();
// static NETWORK_IP: once_cell::sync::OnceCell<RwLock<String>> = once_cell::sync::OnceCell::new();

pub(crate) static DISPLAY_ROTATION: OnceLock<Mutex<String>> = OnceLock::new();
pub(crate) static KEYBOARD_LAYOUT: OnceLock<Mutex<String>> = OnceLock::new();
