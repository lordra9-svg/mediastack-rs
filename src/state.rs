use std::sync::Arc;

use time::OffsetDateTime;

use crate::services::{AuthService, ServiceRegistry};

#[derive(Clone)]
pub struct AppState {
    pub registry: Arc<ServiceRegistry>,
    pub auth: Arc<AuthService>,
    pub started_at: OffsetDateTime,
    pub migration_version: i32,
}

impl AppState {
    pub fn new(
        registry: Arc<ServiceRegistry>,
        auth: Arc<AuthService>,
        started_at: OffsetDateTime,
        migration_version: i32,
    ) -> Self {
        Self {
            registry,
            auth,
            started_at,
            migration_version,
        }
    }
}
