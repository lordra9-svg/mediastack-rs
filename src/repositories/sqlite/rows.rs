use sqlx::FromRow;

use crate::models::{ManagedService, MediaRequest};

#[derive(FromRow)]
pub struct UserRow {
    pub id: i64,
    pub identifier: String,
    pub username: String,
    pub password_hash: String,
}

#[derive(FromRow)]
pub struct SessionUserRow {
    pub session_id: i64,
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

#[derive(FromRow)]
pub struct RequestRow {
    pub id: i64,
    pub version: i64,
    pub kind: String,
    pub title: String,
    pub year: Option<i32>,
    pub service_id: Option<i64>,
    pub remote_id: Option<i64>,
    pub status: String,
    pub note: Option<String>,
    pub added: String,
    pub created_at: String,
    pub updated_at: String,
}

impl From<RequestRow> for MediaRequest {
    fn from(row: RequestRow) -> Self {
        Self {
            id: row.id,
            version: row.version,
            kind: row.kind,
            title: row.title,
            year: row.year,
            service_id: row.service_id,
            remote_id: row.remote_id,
            status: row.status,
            note: row.note,
            added: row.added,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
