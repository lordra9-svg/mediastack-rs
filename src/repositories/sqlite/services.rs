use async_trait::async_trait;
use sqlx::SqlitePool;

use super::map_sqlx;
use super::rows::ServiceRow;
use crate::models::ManagedService;
use crate::repositories::{RepositoryError, ServiceFields, ServiceRepository};

pub struct SqliteServiceRepository {
    pool: SqlitePool,
}

impl SqliteServiceRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl ServiceRepository for SqliteServiceRepository {
    async fn list(&self) -> Result<Vec<ManagedService>, RepositoryError> {
        let rows = sqlx::query_as::<_, ServiceRow>(
            "SELECT id, version, name, kind, base_url, api_key, enable, priority, added, created_at, updated_at FROM services ORDER BY priority ASC, name COLLATE NOCASE ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;

        Ok(rows.into_iter().map(ManagedService::from).collect())
    }

    async fn get(&self, id: i64) -> Result<Option<ManagedService>, RepositoryError> {
        let row = sqlx::query_as::<_, ServiceRow>(
            "SELECT id, version, name, kind, base_url, api_key, enable, priority, added, created_at, updated_at FROM services WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;

        Ok(row.map(ManagedService::from))
    }

    async fn create(
        &self,
        fields: ServiceFields,
        now: &str,
    ) -> Result<ManagedService, RepositoryError> {
        let row = sqlx::query_as::<_, ServiceRow>(
            "INSERT INTO services (version, name, kind, base_url, api_key, enable, priority, added, created_at, updated_at)
             VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             RETURNING id, version, name, kind, base_url, api_key, enable, priority, added, created_at, updated_at",
        )
        .bind(fields.name)
        .bind(fields.kind)
        .bind(fields.base_url)
        .bind(fields.api_key)
        .bind(fields.enable)
        .bind(fields.priority)
        .bind(now)
        .bind(now)
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;

        Ok(row.into())
    }

    async fn update(
        &self,
        id: i64,
        fields: ServiceFields,
        expected_version: i64,
        updated_at: &str,
    ) -> Result<Option<ManagedService>, RepositoryError> {
        let row = sqlx::query_as::<_, ServiceRow>(
            "UPDATE services
             SET version = version + 1,
                 name = ?,
                 kind = ?,
                 base_url = ?,
                 api_key = ?,
                 enable = ?,
                 priority = ?,
                 updated_at = ?
             WHERE id = ? AND version = ?
             RETURNING id, version, name, kind, base_url, api_key, enable, priority, added, created_at, updated_at",
        )
        .bind(fields.name)
        .bind(fields.kind)
        .bind(fields.base_url)
        .bind(fields.api_key)
        .bind(fields.enable)
        .bind(fields.priority)
        .bind(updated_at)
        .bind(id)
        .bind(expected_version)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;

        Ok(row.map(ManagedService::from))
    }

    async fn delete(&self, id: i64) -> Result<bool, RepositoryError> {
        let result = sqlx::query("DELETE FROM services WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;

        Ok(result.rows_affected() > 0)
    }

    async fn delete_if_version(&self, id: i64, version: i64) -> Result<bool, RepositoryError> {
        let result = sqlx::query("DELETE FROM services WHERE id = ? AND version = ?")
            .bind(id)
            .bind(version)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;

        Ok(result.rows_affected() > 0)
    }
}
