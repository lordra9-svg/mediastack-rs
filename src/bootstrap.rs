use std::sync::Arc;

use sqlx::SqlitePool;
use time::OffsetDateTime;

use crate::repositories::ServiceRepository;
use crate::repositories::auth::AuthRepository;
use crate::repositories::sqlite::{SqliteAuthRepository, SqliteServiceRepository};
use crate::services::{AuthService, ServiceRegistry};
use crate::state::AppState;

pub async fn sqlite_state(
    pool: SqlitePool,
    api_key: Option<String>,
    secure_cookies: bool,
) -> AppState {
    let migration_version =
        sqlx::query_scalar::<_, i64>("SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations")
            .fetch_one(&pool)
            .await
            .unwrap_or(0) as i32;
    let service_repository: Arc<dyn ServiceRepository> =
        Arc::new(SqliteServiceRepository::new(pool.clone()));
    let auth_repository: Arc<dyn AuthRepository> = Arc::new(SqliteAuthRepository::new(pool));

    let registry = Arc::new(ServiceRegistry::new(service_repository));
    let auth = Arc::new(AuthService::new(auth_repository, api_key, secure_cookies));

    AppState::new(registry, auth, OffsetDateTime::now_utc(), migration_version)
}
