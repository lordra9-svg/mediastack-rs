pub mod auth;
pub mod registry;
pub mod requests;

pub use auth::{AuthService, AuthStatus, AuthUser, AuthenticatedSession};
pub use registry::{LibraryItemUpdate, ServiceRegistry};
pub use requests::{RequestInput, RequestService};

use serde::Serialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::repositories::RepositoryError;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationError {
    pub property_name: String,
    pub error_message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempted_value: Option<serde_json::Value>,
    pub severity: &'static str,
}

impl ValidationError {
    pub fn new(property_name: impl Into<String>, error_message: impl Into<String>) -> Self {
        Self {
            property_name: property_name.into(),
            error_message: error_message.into(),
            attempted_value: None,
            severity: "error",
        }
    }

    pub fn with_attempted(mut self, attempted_value: impl Into<serde_json::Value>) -> Self {
        self.attempted_value = Some(attempted_value.into());
        self
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("validation failed")]
    Validation(Vec<ValidationError>),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("not implemented: {0}")]
    NotImplemented(String),
    #[error("bad gateway: {0}")]
    BadGateway(String),
    #[error("too many requests: {0}")]
    TooManyRequests(String),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<RepositoryError> for ServiceError {
    fn from(error: RepositoryError) -> Self {
        match error {
            RepositoryError::NotFound => Self::NotFound("record not found".to_string()),
            RepositoryError::Conflict => Self::Conflict("record already exists".to_string()),
            RepositoryError::InvalidServiceLink => Self::Validation(vec![ValidationError::new(
                "serviceId",
                "Selected service was not found or its kind no longer matches; reload and try again",
            )]),
            RepositoryError::ServiceKindInUse => Self::Conflict(
                "service kind cannot be changed while linked requests use it; unlink those requests first"
                    .to_string(),
            ),
            RepositoryError::Internal(error) => Self::Internal(error),
        }
    }
}

pub fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default()
}
