use thiserror::Error;

pub type Result<T> = std::result::Result<T, ConvError>;

#[derive(Debug, Error)]
pub enum ConvError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("unknown format: {0}")]
    UnknownFormat(String),
    #[error("could not detect format of {0}")]
    DetectionFailed(String),
    #[error("no conversion route from '{from}' to '{to}'")]
    NoRoute { from: String, to: String },
    #[error("engine '{0}' is not registered")]
    EngineNotFound(String),
    #[error("engine '{engine}' is unavailable: {reason}")]
    EngineUnavailable { engine: String, reason: String },
    #[error("engine '{engine}' failed: {message}")]
    EngineFailed { engine: String, message: String },
    #[error("operation '{operation}' is not supported for format '{format}'")]
    UnsupportedOperation { format: String, operation: String },
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("output file already exists: {0}")]
    OutputExists(String),
    #[error("operation cancelled")]
    Cancelled,
    #[error("platform error: {0}")]
    Platform(String),
    #[error("internal error: {0}")]
    Internal(String),
}

impl ConvError {
    /// Stable machine-readable code (stored in DB / shown to Dart).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "io",
            Self::UnknownFormat(_) => "unknown_format",
            Self::DetectionFailed(_) => "detection_failed",
            Self::NoRoute { .. } => "no_route",
            Self::EngineNotFound(_) => "engine_not_found",
            Self::EngineUnavailable { .. } => "engine_unavailable",
            Self::EngineFailed { .. } => "engine_failed",
            Self::UnsupportedOperation { .. } => "unsupported_operation",
            Self::InvalidRequest(_) => "invalid_request",
            Self::OutputExists(_) => "output_exists",
            Self::Cancelled => "cancelled",
            Self::Platform(_) => "platform",
            Self::Internal(_) => "internal",
        }
    }
}
