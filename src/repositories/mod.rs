use async_trait::async_trait;

use crate::models::ManagedService;

pub mod auth;
pub mod sqlite;

#[derive(Debug, thiserror::Error)]
pub enum RepositoryError {
    #[error("not found")]
    NotFound,
    #[error("conflict")]
    Conflict,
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
