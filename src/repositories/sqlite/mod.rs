mod auth;
mod requests;
mod rows;
mod services;

pub use auth::SqliteAuthRepository;
pub use requests::SqliteRequestRepository;
pub use services::SqliteServiceRepository;

use crate::repositories::RepositoryError;

pub(crate) fn map_sqlx(error: sqlx::Error) -> RepositoryError {
    match &error {
        sqlx::Error::RowNotFound => RepositoryError::NotFound,
        sqlx::Error::Database(database_error) if database_error.is_unique_violation() => {
            RepositoryError::Conflict
        }
        _ => RepositoryError::Internal(error.into()),
    }
}
