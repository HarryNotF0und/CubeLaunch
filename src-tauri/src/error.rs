//! Unified error type. Every error carries a short user-facing message (Chinese first)
//! and an optional technical detail that is redacted before it leaves the backend.

use serde::Serialize;
use std::fmt;

#[derive(Debug, Clone, Serialize)]
pub struct AppError {
    /// Stable machine-readable code, e.g. `network`, `hash_mismatch`, `cancelled`.
    pub code: String,
    /// Plain-language explanation for the UI.
    pub message: String,
    /// Technical detail for troubleshooting (already redacted).
    pub detail: Option<String>,
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            detail: None,
        }
    }
    pub fn with_detail(mut self, detail: impl fmt::Display) -> Self {
        self.detail = Some(crate::redact::redact(&detail.to_string()));
        self
    }
    pub fn cancelled() -> Self {
        Self::new("cancelled", "操作已取消")
    }
    pub fn is_cancelled(&self) -> bool {
        self.code == "cancelled"
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid", message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new("not_found", message)
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.detail {
            Some(d) => write!(f, "{} ({})", self.message, d),
            None => write!(f, "{}", self.message),
        }
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        let msg = match e.kind() {
            std::io::ErrorKind::PermissionDenied => "没有权限访问文件，文件可能被占用或受保护",
            std::io::ErrorKind::NotFound => "找不到所需的文件或目录",
            std::io::ErrorKind::StorageFull => "磁盘空间不足",
            _ => "文件读写失败",
        };
        AppError::new("io", msg).with_detail(e)
    }
}

impl From<reqwest::Error> for AppError {
    fn from(e: reqwest::Error) -> Self {
        let msg = if e.is_timeout() {
            "网络请求超时，请检查网络或代理设置"
        } else if e.is_connect() {
            "无法连接到服务器，请检查网络或代理设置"
        } else if let Some(s) = e.status() {
            if s.as_u16() == 404 {
                "服务器上找不到请求的资源"
            } else {
                "服务器返回了错误"
            }
        } else {
            "网络请求失败"
        };
        AppError::new("network", msg).with_detail(e)
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        AppError::new("database", "本地数据库操作失败").with_detail(e)
    }
}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        AppError::new("parse", "数据格式解析失败").with_detail(e)
    }
}

impl From<zip::result::ZipError> for AppError {
    fn from(e: zip::result::ZipError) -> Self {
        AppError::new("archive", "压缩包读取失败，文件可能已损坏").with_detail(e)
    }
}

impl From<tauri::Error> for AppError {
    fn from(e: tauri::Error) -> Self {
        AppError::new("internal", "应用内部错误").with_detail(e)
    }
}

/// Attach a user-facing message to any error while keeping the original as detail.
pub trait Context<T> {
    fn ctx(self, message: &str) -> AppResult<T>;
}

impl<T, E: fmt::Display> Context<T> for Result<T, E> {
    fn ctx(self, message: &str) -> AppResult<T> {
        self.map_err(|e| AppError::new("error", message).with_detail(e))
    }
}

impl<T> Context<T> for Option<T> {
    fn ctx(self, message: &str) -> AppResult<T> {
        self.ok_or_else(|| AppError::new("error", message))
    }
}
