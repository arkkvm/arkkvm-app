//! Structured business error types shared by RPC handlers.

mod app_error;
mod codes;

pub use app_error::AppError;
pub use codes::ErrorCode;
