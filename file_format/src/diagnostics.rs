use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ExportDiagnosticLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportDiagnostic {
    pub level: ExportDiagnosticLevel,
    pub code: &'static str,
    pub message: String,
    pub context: Option<String>,
}

impl ExportDiagnostic {
    pub fn info(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            level: ExportDiagnosticLevel::Info,
            code,
            message: message.into(),
            context: None,
        }
    }
    pub fn warning(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            level: ExportDiagnosticLevel::Warning,
            code,
            message: message.into(),
            context: None,
        }
    }
    pub fn error(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            level: ExportDiagnosticLevel::Error,
            code,
            message: message.into(),
            context: None,
        }
    }
    pub fn with_context(mut self, ctx: impl Into<String>) -> Self {
        self.context = Some(ctx.into());
        self
    }
}
