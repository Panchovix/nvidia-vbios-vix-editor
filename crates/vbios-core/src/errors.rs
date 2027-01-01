//! Versioned errors shared by the offline ROM and editor APIs.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::fmt;

/// Error code used by [`FormatError`] for unrecognized or structurally invalid ROM formats.
pub const CODE_UNSUPPORTED_FORMAT: &str = "UNSUPPORTED_FORMAT";
/// Error code for invalid or non-image inputs.
pub const CODE_INVALID_IMAGE: &str = "INVALID_IMAGE";
/// Error code for filesystem I/O failures.
pub const CODE_IO_ERROR: &str = "IO_ERROR";

/// Result alias using [`VbiosError`].
pub type VbiosResult<T> = std::result::Result<T, VbiosError>;
/// Convenience alias matching [`VbiosResult`].
pub type Result<T> = VbiosResult<T>;
/// Result alias using [`FormatError`].
pub type FormatResult<T> = std::result::Result<T, FormatError>;

/// Structured, versioned error matching the schema-v1 error payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VbiosError {
    pub code: String,
    pub message: String,
    pub details: Value,
}

impl VbiosError {
    /// Creates an error with an empty JSON object for `details`.
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: Value::Object(Map::new()),
        }
    }

    /// Creates an error with explicit structured `details`.
    pub fn with_details(code: impl Into<String>, message: impl Into<String>, details: Value) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details,
        }
    }

    /// Creates an `UNSUPPORTED_FORMAT` error (equivalent to [`FormatError::new`]).
    pub fn format(message: impl Into<String>) -> Self {
        Self::new(CODE_UNSUPPORTED_FORMAT, message)
    }

    /// Creates an `UNSUPPORTED_FORMAT` error with structured `details`.
    pub fn format_with_details(message: impl Into<String>, details: Value) -> Self {
        Self::with_details(CODE_UNSUPPORTED_FORMAT, message, details)
    }

    /// Creates an `INVALID_IMAGE` error.
    pub fn invalid_image(message: impl Into<String>) -> Self {
        Self::new(CODE_INVALID_IMAGE, message)
    }

    /// Creates an `IO_ERROR` error.
    pub fn io(message: impl Into<String>) -> Self {
        Self::new(CODE_IO_ERROR, message)
    }

    /// Returns `true` when this error represents a format error (`UNSUPPORTED_FORMAT`).
    pub fn is_format_error(&self) -> bool {
        self.code == CODE_UNSUPPORTED_FORMAT
    }

    /// Serializes the inner `{"code", "message", "details"}` object.
    pub fn to_error_dict(&self) -> Value {
        json!({
            "code": self.code,
            "message": self.message,
            "details": self.details,
        })
    }

    /// Serializes the schema-v1 error envelope `{"schema_version": 1, "error": {...}}`.
    pub fn to_dict(&self) -> Value {
        json!({
            "schema_version": 1,
            "error": self.to_error_dict(),
        })
    }
}

impl fmt::Display for VbiosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for VbiosError {}

/// Structural/format recognition error carrying the stable `UNSUPPORTED_FORMAT` code.
///
/// Converts into [`VbiosError`] via `From<FormatError>`, preserving Python's
/// `FormatError(VbiosError)` hierarchy for `?` propagation and targeted handling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormatError {
    pub message: String,
    pub details: Value,
}

impl FormatError {
    /// Stable error code for all format errors.
    pub const CODE: &'static str = CODE_UNSUPPORTED_FORMAT;

    /// Creates a format error with an empty JSON object for `details`.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            details: Value::Object(Map::new()),
        }
    }

    /// Creates a format error with explicit structured `details`.
    pub fn with_details(message: impl Into<String>, details: Value) -> Self {
        Self {
            message: message.into(),
            details,
        }
    }

    /// Returns the stable error code (`"UNSUPPORTED_FORMAT"`).
    pub fn code(&self) -> &'static str {
        Self::CODE
    }

    /// Converts this format error into a [`VbiosError`].
    pub fn into_vbios_error(self) -> VbiosError {
        VbiosError {
            code: Self::CODE.to_string(),
            message: self.message,
            details: self.details,
        }
    }

    /// Serializes the inner `{"code", "message", "details"}` object.
    pub fn to_error_dict(&self) -> Value {
        json!({
            "code": Self::CODE,
            "message": self.message,
            "details": self.details,
        })
    }

    /// Serializes the schema-v1 error envelope `{"schema_version": 1, "error": {...}}`.
    pub fn to_dict(&self) -> Value {
        json!({
            "schema_version": 1,
            "error": self.to_error_dict(),
        })
    }
}

impl From<FormatError> for VbiosError {
    fn from(err: FormatError) -> Self {
        err.into_vbios_error()
    }
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FormatError {}

/// Convenience helper returning a `VbiosError` with code `UNSUPPORTED_FORMAT`.
pub fn format_error(message: impl Into<String>) -> VbiosError {
    VbiosError::format(message)
}

/// Convenience helper returning a `VbiosError` with code `UNSUPPORTED_FORMAT` and `details`.
pub fn format_error_with_details(message: impl Into<String>, details: Value) -> VbiosError {
    VbiosError::format_with_details(message, details)
}
