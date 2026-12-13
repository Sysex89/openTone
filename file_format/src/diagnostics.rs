use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ExportDiagnosticLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportDiagnostic {
    pub level: ExportDiagnosticLevel,
    /// A fixed code when made here; owned when read back (from a `.diagnostics.json`, say).
    pub code: Cow<'static, str>,
    pub message: String,
    pub context: Option<String>,
}

impl ExportDiagnostic {
    pub fn info(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            level: ExportDiagnosticLevel::Info,
            code: Cow::Borrowed(code),
            message: message.into(),
            context: None,
        }
    }
    pub fn warning(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            level: ExportDiagnosticLevel::Warning,
            code: Cow::Borrowed(code),
            message: message.into(),
            context: None,
        }
    }
    pub fn error(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            level: ExportDiagnosticLevel::Error,
            code: Cow::Borrowed(code),
            message: message.into(),
            context: None,
        }
    }
    pub fn with_context(mut self, ctx: impl Into<String>) -> Self {
        self.context = Some(ctx.into());
        self
    }
}
