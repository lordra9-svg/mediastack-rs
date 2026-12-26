use serde::Serialize;

use crate::models::ManagedService;
use crate::services::ServiceRegistry;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceResource {
    pub id: i64,
    pub version: i64,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub api_key: String,
    pub enable: bool,
    pub priority: i32,
    pub added: String,
}

impl ServiceResource {
    pub fn from_service(service: &ManagedService) -> Self {
        Self {
            id: service.id,
            version: service.version,
            name: service.name.clone(),
            kind: service.kind.clone(),
            base_url: service.base_url.clone(),
            api_key: ServiceRegistry::mask_secret().to_string(),
            enable: service.enable,
            priority: service.priority,
            added: service.added.clone(),
        }
    }
}
