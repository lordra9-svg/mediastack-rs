use std::sync::Arc;

use time::OffsetDateTime;

use crate::services::{AuthService, RequestService, ServiceRegistry};

#[derive(Clone)]
pub struct AppState {
    pub registry: Arc<ServiceRegistry>,
    pub requests: Arc<RequestService>,
    pub auth: Arc<AuthService>,
    pub started_at: OffsetDateTime,
    pub migration_version: i32,
}

impl AppState {
    pub fn new(
        registry: Arc<ServiceRegistry>,
        requests: Arc<RequestService>,
        auth: Arc<AuthService>,
        started_at: OffsetDateTime,
        migration_version: i32,
    ) -> Self {
        Self {
            registry,
            requests,
            auth,
            started_at,
            migration_version,
        }
    }
}
