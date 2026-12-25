use sqlx::FromRow;

use crate::models::ManagedService;

#[derive(FromRow)]
pub struct UserRow {
    pub id: i64,
    pub identifier: String,
    pub username: String,
    pub password_hash: String,
}

#[derive(FromRow)]
pub struct ServiceRow {
    pub id: i64,
    pub version: i64,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub api_key: String,
    pub enable: bool,
    pub priority: i32,
    pub added: String,
    pub created_at: String,
    pub updated_at: String,
}

impl From<ServiceRow> for ManagedService {
    fn from(row: ServiceRow) -> Self {
        Self {
            id: row.id,
            version: row.version,
            name: row.name,
            kind: row.kind,
            base_url: row.base_url,
            api_key: row.api_key,
            enable: row.enable,
            priority: row.priority,
            added: row.added,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
