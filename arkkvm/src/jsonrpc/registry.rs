//! RPC handler trait, adapter types, and method registry.

use std::collections::HashMap;
use std::sync::Arc;
use std::{format, panic};

use anyhow::{Result, anyhow};
use futures::future::BoxFuture;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tracing::error;

pub trait RpcHandler: Send + Sync {
    /// Execute RPC method
    fn call(&self, params: Option<Value>) -> Result<Value>;

    /// Execute RPC method asynchronously; `session_id` is the initiating peer session.
    fn call_async<'a>(
        &'a self,
        params: Option<Value>,
        session_id: &'a str,
    ) -> BoxFuture<'a, Result<Value>>;
}

/// Simple function handler
pub struct FunctionHandler<F> {
    func: F,
}

impl<F> FunctionHandler<F>
where
    F: Fn(Option<Value>) -> Result<Value> + Send + Sync,
{
    pub fn new(func: F) -> Self {
        Self { func }
    }
}

impl<F> RpcHandler for FunctionHandler<F>
where
    F: Fn(Option<Value>) -> Result<Value> + Send + Sync,
{
    fn call(&self, params: Option<Value>) -> Result<Value> {
        (self.func)(params)
    }

    fn call_async<'a>(
        &'a self,
        params: Option<Value>,
        _session_id: &'a str,
    ) -> BoxFuture<'a, Result<Value>> {
        Box::pin(async move { self.call(params) })
    }
}

/// Typed parameter handler
pub struct TypedHandler<P, R, F> {
    func: F,
    _phantom: std::marker::PhantomData<(P, R)>,
}

impl<P, R, F> TypedHandler<P, R, F>
where
    P: DeserializeOwned + Send + Sync + 'static,
    R: Serialize + Send + Sync + 'static,
    F: Fn(P) -> Result<R> + Send + Sync,
{
    pub fn new(func: F) -> Self {
        Self { func, _phantom: std::marker::PhantomData }
    }
}

impl<P, R, F> RpcHandler for TypedHandler<P, R, F>
where
    P: DeserializeOwned + Send + Sync + 'static,
    R: Serialize + Send + Sync + 'static,
    F: Fn(P) -> Result<R> + Send + Sync,
{
    fn call(&self, params: Option<Value>) -> Result<Value> {
        let result = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            let params = match params {
                Some(p) => convert_parameters::<P>(p)
                    .map_err(|e| anyhow!("Parameter conversion failed: {}", e))?,
                None => return Err(anyhow!("Missing required parameters")),
            };

            let result = (self.func)(params)?;
            serde_json::to_value(result).map_err(|e| anyhow!("Serialization failed: {}", e))
        }));

        match result {
            Ok(value) => value,
            Err(panic_payload) => {
                let error_msg = if let Some(s) = panic_payload.downcast_ref::<&str>() {
                    format!("Handler panicked: {}", s)
                } else if let Some(s) = panic_payload.downcast_ref::<String>() {
                    format!("Handler panicked: {}", s)
                } else {
                    "Handler panicked with unknown payload".to_string()
                };
                error!("RPC handler panic recovered: {}", error_msg);
                Err(anyhow!("Internal error: {}", error_msg))
            }
        }
    }

    fn call_async<'a>(
        &'a self,
        params: Option<Value>,
        _session_id: &'a str,
    ) -> BoxFuture<'a, Result<Value>> {
        Box::pin(async move { self.call(params) })
    }
}

/// No parameters handler
pub struct NoParamsHandler<R, F> {
    func: F,
    _phantom: std::marker::PhantomData<R>,
}

impl<R, F> NoParamsHandler<R, F>
where
    R: Serialize + Send + Sync + 'static,
    F: Fn() -> Result<R> + Send + Sync,
{
    pub fn new(func: F) -> Self {
        Self { func, _phantom: std::marker::PhantomData }
    }
}

impl<R, F> RpcHandler for NoParamsHandler<R, F>
where
    R: Serialize + Send + Sync + 'static,
    F: Fn() -> Result<R> + Send + Sync,
{
    fn call(&self, _params: Option<Value>) -> Result<Value> {
        let result = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            let result = (self.func)()?;
            serde_json::to_value(result).map_err(|e| anyhow!("Serialization failed: {}", e))
        }));

        match result {
            Ok(value) => value,
            Err(panic_payload) => {
                let error_msg = if let Some(s) = panic_payload.downcast_ref::<&str>() {
                    format!("Handler panicked: {}", s)
                } else if let Some(s) = panic_payload.downcast_ref::<String>() {
                    format!("Handler panicked: {}", s)
                } else {
                    "Handler panicked with unknown payload".to_string()
                };
                error!("RPC handler panic recovered: {}", error_msg);
                Err(anyhow!("Internal error: {}", error_msg))
            }
        }
    }

    fn call_async<'a>(
        &'a self,
        params: Option<Value>,
        _session_id: &'a str,
    ) -> BoxFuture<'a, Result<Value>> {
        Box::pin(async move { self.call(params) })
    }
}

pub struct AsyncHandler<F> {
    func: F,
}

impl<F> AsyncHandler<F>
where
    F: Fn(Option<Value>) -> BoxFuture<'static, Result<Value>> + Send + Sync + 'static,
{
    pub fn new(func: F) -> Self {
        Self { func }
    }
}

impl<F> RpcHandler for AsyncHandler<F>
where
    F: Fn(Option<Value>) -> BoxFuture<'static, Result<Value>> + Send + Sync + 'static,
{
    fn call(&self, params: Option<Value>) -> Result<Value> {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on((self.func)(params))
        })
    }

    fn call_async<'a>(
        &'a self,
        params: Option<Value>,
        _session_id: &'a str,
    ) -> BoxFuture<'a, Result<Value>> {
        Box::pin(async move { (self.func)(params).await })
    }
}

/// Async handler that also receives the initiating session_id.
pub struct AsyncSessionHandler<F> {
    func: F,
}

impl<F> AsyncSessionHandler<F>
where
    F: Fn(Option<Value>, String) -> BoxFuture<'static, Result<Value>> + Send + Sync + 'static,
{
    pub fn new(func: F) -> Self {
        Self { func }
    }
}

impl<F> RpcHandler for AsyncSessionHandler<F>
where
    F: Fn(Option<Value>, String) -> BoxFuture<'static, Result<Value>> + Send + Sync + 'static,
{
    fn call(&self, params: Option<Value>) -> Result<Value> {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on((self.func)(params, String::new()))
        })
    }

    fn call_async<'a>(
        &'a self,
        params: Option<Value>,
        session_id: &'a str,
    ) -> BoxFuture<'a, Result<Value>> {
        let session_id = session_id.to_string();
        Box::pin(async move { (self.func)(params, session_id).await })
    }
}

/// Provides flexible parameter type conversion with fallback strategies
fn convert_parameters<P: DeserializeOwned>(params: Value) -> Result<P> {
    // First try direct deserialization
    match serde_json::from_value::<P>(params.clone()) {
        Ok(result) => Ok(result),
        Err(primary_error) => {
            // Try enhanced conversion strategies
            // match enhanced_parameter_conversion::<P>(&params) {
            //     Ok(result) => Ok(result),
            //     Err(_) => {
            //         // Return the original error for better debugging
            //         Err(anyhow!("Parameter conversion failed: {}", primary_error))
            //     }
            // }
            Err(anyhow!("Parameter conversion failed: {}", primary_error))
        }
    }
}

/// Enhanced parameter conversion with type coercion strategies
// fn enhanced_parameter_conversion<P: DeserializeOwned>(params: &Value) -> Result<P> {
//     match params {
//         // Handle object parameters - convert Map to Struct via JSON round-trip
//         Value::Object(map) => {
//             let converted_map = convert_object_values(map)?;
//             let json_value = Value::Object(converted_map);
//             serde_json::from_value(json_value)
//                 .map_err(|e| anyhow!("Object conversion failed: {}", e))
//         }

//         // Handle array parameters with element type conversion
//         Value::Array(arr) => {
//             let converted_array = convert_array_values(arr)?;
//             let json_value = Value::Array(converted_array);
//             serde_json::from_value(json_value)
//                 .map_err(|e| anyhow!("Array conversion failed: {}", e))
//         }

//         // Handle scalar values with type coercion
//         _ => {
//             let converted_value = convert_scalar_value(params)?;
//             serde_json::from_value(converted_value)
//                 .map_err(|e| anyhow!("Scalar conversion failed: {}", e))
//         }
//     }
// }

/// Convert object values with type coercion
// fn convert_object_values(
//     map: &serde_json::Map<String, Value>,
// ) -> Result<serde_json::Map<String, Value>> {
//     let mut converted_map = serde_json::Map::new();

//     for (key, value) in map {
//         let converted_value = match value {
//             // Convert float64 to integer types where reasonable
//             Value::Number(n) if n.is_f64() => {
//                 if let Some(f_val) = n.as_f64() {
//                     if f_val.fract() == 0.0 && f_val >= 0.0 && f_val <= u32::MAX as f64 {
//                         Value::Number(serde_json::Number::from(f_val as u32))
//                     } else {
//                         value.clone()
//                     }
//                 } else {
//                     value.clone()
//                 }
//             }

//             // Convert string numbers to actual numbers where appropriate
//             Value::String(s) => {
//                 if let Ok(int_val) = s.parse::<i64>() {
//                     Value::Number(serde_json::Number::from(int_val))
//                 } else if let Ok(float_val) = s.parse::<f64>() {
//                     if let Some(number) = serde_json::Number::from_f64(float_val) {
//                         Value::Number(number)
//                     } else {
//                         // Invalid float, keep as string
//                         value.clone()
//                     }
//                 } else {
//                     value.clone()
//                 }
//             }

//             // Recursively convert nested objects and arrays
//             Value::Object(nested_map) => Value::Object(convert_object_values(nested_map)?),

//             Value::Array(nested_array) => Value::Array(convert_array_values(nested_array)?),

//             _ => value.clone(),
//         };

//         converted_map.insert(key.clone(), converted_value);
//     }

//     Ok(converted_map)
// }

/// Convert array values with element type coercion
// fn convert_array_values(arr: &[Value]) -> Result<Vec<Value>> {
//     let mut converted_array = Vec::new();

//     for value in arr {
//         let converted_value = match value {
//             // Convert float64 to uint8 for byte arrays
//             Value::Number(n) if n.is_f64() => {
//                 if let Some(f_val) = n.as_f64() {
//                     if (0.0..=255.0).contains(&f_val) && f_val.fract() == 0.0 {
//                         Value::Number(serde_json::Number::from(f_val as u8))
//                     } else {
//                         value.clone()
//                     }
//                 } else {
//                     value.clone()
//                 }
//             }

//             // Recursively convert nested structures
//             Value::Object(nested_map) => Value::Object(convert_object_values(nested_map)?),

//             Value::Array(nested_array) => Value::Array(convert_array_values(nested_array)?),

//             _ => value.clone(),
//         };

//         converted_array.push(converted_value);
//     }

//     Ok(converted_array)
// }

/// Convert scalar values with type coercion
// fn convert_scalar_value(value: &Value) -> Result<Value> {
//     match value {
//         Value::Number(n) if n.is_f64() => {
//             if let Some(f_val) = n.as_f64() {
//                 // Convert float to int if it's a whole number and within reasonable range
//                 if f_val.fract() == 0.0 && f_val >= i32::MIN as f64 && f_val <= i32::MAX as f64 {
//                     Ok(Value::Number(serde_json::Number::from(f_val as i32)))
//                 } else {
//                     Ok(value.clone())
//                 }
//             } else {
//                 Ok(value.clone())
//             }
//         }

//         Value::String(s) => {
//             // Try to convert string numbers to actual numbers
//             if let Ok(int_val) = s.parse::<i64>() {
//                 Ok(Value::Number(serde_json::Number::from(int_val)))
//             } else if let Ok(float_val) = s.parse::<f64>() {
//                 if let Some(number) = serde_json::Number::from_f64(float_val) {
//                     Ok(Value::Number(number))
//                 } else {
//                     // Invalid float, keep as string
//                     Ok(value.clone())
//                 }
//             } else {
//                 Ok(value.clone())
//             }
//         }

//         _ => Ok(value.clone()),
//     }
// }

/// RPC handler registry
pub struct RpcRegistry {
    handlers: HashMap<String, Arc<dyn RpcHandler>>,
}

impl RpcRegistry {
    /// Create new registry
    pub fn new() -> Self {
        Self { handlers: HashMap::new() }
    }

    /// Register RPC handler
    pub fn register<H>(&mut self, method: &str, handler: H)
    where
        H: RpcHandler + 'static,
    {
        self.handlers.insert(method.to_string(), Arc::new(handler));
    }

    /// Register function handler
    pub fn register_function<F>(&mut self, method: &str, func: F)
    where
        F: Fn(Option<Value>) -> Result<Value> + Send + Sync + 'static,
    {
        self.register(method, FunctionHandler::new(func));
    }

    /// Register typed handler
    pub fn register_typed<P, R, F>(&mut self, method: &str, func: F)
    where
        P: DeserializeOwned + Send + Sync + 'static,
        R: Serialize + Send + Sync + 'static,
        F: Fn(P) -> Result<R> + Send + Sync + 'static,
    {
        self.register(method, TypedHandler::new(func));
    }

    /// Register no-parameters handler
    pub fn register_no_params<R, F>(&mut self, method: &str, func: F)
    where
        R: Serialize + Send + Sync + 'static,
        F: Fn() -> Result<R> + Send + Sync + 'static,
    {
        self.register(method, NoParamsHandler::new(func));
    }

    /// Get handler
    pub fn get_handler(&self, method: &str) -> Option<&Arc<dyn RpcHandler>> {
        self.handlers.get(method)
    }

    /// List all registered methods
    pub fn list_methods(&self) -> Vec<&String> {
        self.handlers.keys().collect()
    }

    /// Register asynchronous handler
    pub fn register_async<F>(&mut self, method: &str, func: F)
    where
        F: Fn(Option<Value>) -> BoxFuture<'static, Result<Value>> + Send + Sync + 'static,
    {
        self.register(method, AsyncHandler::new(func));
    }

    /// Register asynchronous handler that receives the initiating session_id
    pub fn register_async_with_session<F>(&mut self, method: &str, func: F)
    where
        F: Fn(Option<Value>, String) -> BoxFuture<'static, Result<Value>> + Send + Sync + 'static,
    {
        self.register(method, AsyncSessionHandler::new(func));
    }
}

impl Default for RpcRegistry {
    fn default() -> Self {
        Self::new()
    }
}
