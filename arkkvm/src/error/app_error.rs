//! `AppError` is the handler-facing business error. It is converted into
//! `anyhow::Error` and later downcast by the JSON-RPC bridge, which renders the
//! legacy top-level fields and the structured `data` object.

use serde_json::Value;

use super::ErrorCode;

#[derive(Debug, Clone)]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
    /// Optional business context. Kept nested as `data.extra` so it can never
    /// override the reserved `code`/`message`/`value` keys.
    pub extra: Option<Value>,
}

impl AppError {
    pub fn new(code: ErrorCode) -> Self {
        Self { code, message: code.default_message().to_string(), extra: None }
    }

    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();
        self
    }

    /// Use only when a client actually needs structured context; prefer adding a
    /// first-class code when the value is something clients branch on.
    /// `extra` must be a small JSON object (documented keys, <= 4 KB); callers
    /// are responsible for keeping secrets out of it.
    pub fn with_extra(mut self, extra: Value) -> Self {
        debug_assert!(extra.is_object(), "AppError.extra must be a JSON object");
        self.extra = Some(extra);
        self
    }

    /// Wire shape: `data = { code, message, value, extra? }`.
    pub fn to_data_json(&self) -> Value {
        let mut data = serde_json::json!({
            "code": self.code.as_str(),
            "message": self.message,
            "value": self.code.value(),
        });
        if let Some(extra) = &self.extra {
            if let Some(map) = data.as_object_mut() {
                map.insert("extra".to_string(), extra.clone());
            }
        }
        data
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for AppError {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn data_has_three_reserved_fields_without_extra() {
        let data = AppError::new(ErrorCode::VmUrlUnreachable)
            .with_message("range probe failed")
            .to_data_json();
        assert_eq!(data["code"], "vmUrlUnreachable");
        assert_eq!(data["message"], "range probe failed");
        assert_eq!(data["value"], -12002);
        assert!(data.get("extra").is_none());
    }

    #[test]
    fn extra_is_nested_and_cannot_override_reserved_keys() {
        let data = AppError::new(ErrorCode::StorageFileExists)
            .with_message("file already exists")
            .with_extra(json!({ "filename": "a.iso", "code": "not-the-type" }))
            .to_data_json();
        assert_eq!(data["code"], "storageFileExists");
        assert_eq!(data["message"], "file already exists");
        assert_eq!(data["value"], -13002);
        assert_eq!(data["extra"]["filename"], "a.iso");
        assert_eq!(data["extra"]["code"], "not-the-type");
    }
}
