//! JSON-RPC 2.0 protocol types and error helpers.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{AppError, ErrorCode};

/// JSON-RPC 2.0 request structure
#[derive(Debug, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub method: String,
    #[serde(default)]
    pub params: Option<Value>,
    pub id: Option<Value>,
}

/// JSON-RPC 2.0 response structure
#[derive(Debug, Serialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
    pub id: Option<Value>,
}

/// JSON-RPC 2.0 event structure (notification)
#[derive(Debug, Serialize)]
pub struct JsonRpcEvent {
    pub jsonrpc: String,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// JSON-RPC error structure
#[derive(Debug, Serialize)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

pub(crate) const JSONRPC_VERSION: &str = "2.0";

impl JsonRpcError {
    /// Parse error (-32700)
    pub fn parse_error() -> Self {
        Self { code: -32700, message: "Parse error".to_string(), data: None }
    }

    /// Invalid request (-32600)
    pub fn invalid_request() -> Self {
        Self { code: -32600, message: "Invalid Request".to_string(), data: None }
    }

    /// Method not found (-32601)
    pub fn method_not_found() -> Self {
        Self { code: -32601, message: "Method not found".to_string(), data: None }
    }

    /// Invalid params (-32602)
    pub fn invalid_params(data: Option<Value>) -> Self {
        Self { code: -32602, message: "Invalid params".to_string(), data }
    }

    /// Map a handler error to the wire error. Every handler error carries a
    /// structured `data = { code, message, value }`; protocol errors keep their
    /// own constructors above.
    pub fn from_handler_error(err: &anyhow::Error) -> Self {
        if let Some(app) = err.downcast_ref::<AppError>() {
            return Self::from_app(app);
        }
        // Transitional: control handlers that still return anyhow strings.
        if let Some(app) = crate::control_lease::control_app_error(err) {
            return Self::from_app(&app);
        }
        let app = AppError::new(ErrorCode::RpcInternal).with_message(err.to_string());
        Self::from_app(&app)
    }

    /// Render the legacy top-level fields plus the structured `data` object.
    pub(crate) fn from_app(app: &AppError) -> Self {
        let (code, message) = if app.code.is_control() {
            (-32001, app.message.clone())
        } else {
            (-32603, "Internal error".to_string())
        };
        Self { code, message, data: Some(app.to_data_json()) }
    }
}

/// Build an error response; reduces duplicate Response construction in handle_message
pub(crate) fn error_response(error: JsonRpcError, id: Option<Value>) -> JsonRpcResponse {
    JsonRpcResponse { jsonrpc: JSONRPC_VERSION.to_string(), result: None, error: Some(error), id }
}

#[cfg(test)]
mod error_bridge_tests {
    use super::*;
    use anyhow::Context as _;

    #[test]
    fn non_control_error_uses_data_object() {
        let err = JsonRpcError::from_handler_error(&anyhow::Error::new(
            AppError::new(ErrorCode::VmAlreadyMounted)
                .with_message("another virtual media is already mounted"),
        ));
        assert_eq!(err.code, -32603);
        assert_eq!(err.message, "Internal error");
        let data = err.data.expect("data");
        assert_eq!(data["code"].as_str(), Some("vmAlreadyMounted"));
        assert_eq!(data["message"].as_str(), Some("another virtual media is already mounted"));
        assert_eq!(data["value"].as_i64(), Some(-12001));
    }

    #[test]
    fn control_error_keeps_legacy_top_level_fields() {
        let err = JsonRpcError::from_handler_error(&anyhow::Error::new(
            AppError::new(ErrorCode::ControlDenied).with_message("controlDenied: nope"),
        ));
        assert_eq!(err.code, -32001);
        assert_eq!(err.message, "controlDenied: nope");
        let data = err.data.expect("data");
        assert_eq!(data["code"].as_str(), Some("controlDenied"));
        assert_eq!(data["value"].as_i64(), Some(-11001));
    }

    #[test]
    fn fallback_is_rpc_internal_object() {
        let err = JsonRpcError::from_handler_error(&anyhow::anyhow!("boom"));
        assert_eq!(err.code, -32603);
        assert_eq!(err.message, "Internal error");
        let data = err.data.expect("data");
        assert_eq!(data["code"].as_str(), Some("rpcInternal"));
        assert_eq!(data["message"].as_str(), Some("boom"));
        assert_eq!(data["value"].as_i64(), Some(-19001));
    }

    #[test]
    fn protocol_errors_keep_their_shape() {
        assert!(JsonRpcError::parse_error().data.is_none());
        assert_eq!(JsonRpcError::invalid_request().code, -32600);
        assert_eq!(JsonRpcError::method_not_found().code, -32601);
        assert_eq!(JsonRpcError::invalid_params(None).code, -32602);
    }

    #[test]
    fn downcast_survives_context() {
        let err = anyhow::Error::new(AppError::new(ErrorCode::VmUrlUnreachable))
            .context("while mounting");
        assert!(err.downcast_ref::<AppError>().is_some());
    }
}
