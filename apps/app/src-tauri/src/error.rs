//! The error type commands return: a Japanese message for the user.

use std::fmt;

/// An error shown to the user. Serializes as its message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppError {
    pub message: String,
}

impl AppError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AppError {}

impl serde::Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.message)
    }
}

impl From<sukima_store::StoreError> for AppError {
    fn from(e: sukima_store::StoreError) -> Self {
        match e {
            sukima_store::StoreError::NotFound { .. } => Self::new("見つかりませんでした"),
            sukima_store::StoreError::Rejected(message) => Self::new(message),
            other => Self::new(format!("データベースのエラー：{other}")),
        }
    }
}

impl From<sukima_core::CoreError> for AppError {
    fn from(e: sukima_core::CoreError) -> Self {
        Self::new(format!("日時の計算ができません：{e}"))
    }
}
