use std::sync::Arc;

use sqlx::SqlitePool;
use time::OffsetDateTime;

use crate::repositories::auth::AuthRepository;
use crate::repositories::sqlite::{
    SqliteAuthRepository, SqliteRequestRepository, SqliteServiceRepository,
};
use crate::repositories::{RequestRepository, ServiceRepository};
use crate::services::{AuthService, RequestService, ServiceRegistry};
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
    let request_repository: Arc<dyn RequestRepository> =
        Arc::new(SqliteRequestRepository::new(pool.clone()));
    let auth_repository: Arc<dyn AuthRepository> = Arc::new(SqliteAuthRepository::new(pool));

    let registry = Arc::new(ServiceRegistry::new(service_repository.clone()));
    let requests = Arc::new(RequestService::new(request_repository, service_repository));
    let auth = Arc::new(AuthService::new(auth_repository, api_key, secure_cookies));

    AppState::new(
        registry,
        requests,
        auth,
        OffsetDateTime::now_utc(),
        migration_version,
    )
}
