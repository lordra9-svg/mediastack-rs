mod auth;
mod requests;
mod rows;
mod services;

pub use auth::SqliteAuthRepository;
pub use requests::SqliteRequestRepository;
pub use services::SqliteServiceRepository;

use crate::repositories::RepositoryError;

pub(crate) fn map_sqlx(error: sqlx::Error) -> RepositoryError {
    match error {
        sqlx::Error::RowNotFound => RepositoryError::NotFound,
        sqlx::Error::Database(database_error) => {
            if database_error.is_unique_violation() {
                RepositoryError::Conflict
            } else if database_error
                .message()
                .contains("media_service_kind_in_use")
            {
                RepositoryError::ServiceKindInUse
            } else if database_error.is_foreign_key_violation()
                || database_error
                    .message()
                    .contains("media_request_service_kind_mismatch")
            {
                RepositoryError::InvalidServiceLink
            } else {
                RepositoryError::Internal(sqlx::Error::Database(database_error).into())
            }
        }
        other => RepositoryError::Internal(other.into()),
    }
}
