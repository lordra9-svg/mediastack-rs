use async_trait::async_trait;

use crate::models::{ManagedService, MediaRequest};

pub mod auth;
pub mod sqlite;

#[derive(Debug, thiserror::Error)]
pub enum RepositoryError {
    #[error("not found")]
    NotFound,
    #[error("conflict")]
    Conflict,
    #[error("invalid service link")]
    InvalidServiceLink,
    #[error("service kind is in use")]
    ServiceKindInUse,
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

pub struct ServiceFields {
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub api_key: String,
    pub enable: bool,
    pub priority: i32,
}

pub struct RequestFields {
    pub kind: String,
    pub title: String,
    pub year: Option<i32>,
    pub service_id: Option<i64>,
    pub remote_id: Option<i64>,
    pub status: String,
    pub note: Option<String>,
}

#[async_trait]
pub trait ServiceRepository: Send + Sync {
    async fn list(&self) -> Result<Vec<ManagedService>, RepositoryError>;
    async fn get(&self, id: i64) -> Result<Option<ManagedService>, RepositoryError>;
    async fn create(
        &self,
        fields: ServiceFields,
        now: &str,
    ) -> Result<ManagedService, RepositoryError>;
    async fn update(
        &self,
        id: i64,
        fields: ServiceFields,
        expected_version: i64,
        updated_at: &str,
    ) -> Result<Option<ManagedService>, RepositoryError>;
    async fn delete(&self, id: i64) -> Result<bool, RepositoryError>;
    async fn delete_if_version(&self, id: i64, version: i64) -> Result<bool, RepositoryError>;
}

#[async_trait]
pub trait RequestRepository: Send + Sync {
    async fn history_id(&self) -> Result<String, RepositoryError>;
    async fn list(&self) -> Result<Vec<MediaRequest>, RepositoryError>;
    async fn get(&self, id: i64) -> Result<Option<MediaRequest>, RepositoryError>;
    async fn create(
        &self,
        fields: RequestFields,
        now: &str,
    ) -> Result<MediaRequest, RepositoryError>;
    async fn update(
        &self,
        id: i64,
        fields: RequestFields,
        expected_version: i64,
        updated_at: &str,
    ) -> Result<Option<MediaRequest>, RepositoryError>;
    async fn delete(&self, id: i64) -> Result<bool, RepositoryError>;
    async fn delete_if_version(&self, id: i64, version: i64) -> Result<bool, RepositoryError>;
}
