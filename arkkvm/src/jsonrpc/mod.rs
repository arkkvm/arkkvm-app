//! JSON-RPC 2.0 protocol implementation for remote procedure calls.
//!
//! This module provides a complete JSON-RPC 2.0 implementation for handling
//! RPC requests sent through WebRTC data channels. It supports method calls,
//! error handling, and event notifications.
//!
//! # Components
//! - `JsonRpcRequest`, `JsonRpcResponse`, `JsonRpcEvent`: Protocol data structures
//! - `RpcHandler` trait: Handler interface definition
//! - `RpcRegistry`: Method registration and management
//! - `JsonRpcProcessor`: Main message processor
//!
//! # Safety
//! - Input validation and parameter checking
//! - Error handling to prevent panics
//! - Type-safe parameter serialization/deserialization

use std::sync::Arc;

pub mod acl;
pub mod handlers;
pub mod processor;
pub mod protocol;
pub mod register;
pub mod registry;

pub use acl::{AGENT_FORBIDDEN_METHODS, agent_forbidden_method};
pub use processor::{
    JsonRpcProcessor, broadcast_atx_led_state, broadcast_keyboard_led_state, broadcast_ota_state,
    broadcast_usb_state,
};
pub use protocol::{JsonRpcError, JsonRpcEvent, JsonRpcRequest, JsonRpcResponse};
pub use register::create_default_registry;
pub use registry::{
    AsyncHandler, AsyncSessionHandler, FunctionHandler, NoParamsHandler, RpcHandler, RpcRegistry,
    TypedHandler,
};

lazy_static::lazy_static! {
    pub static ref PROCESSOR: JsonRpcProcessor =
        JsonRpcProcessor::new(Arc::new(create_default_registry()));
}
