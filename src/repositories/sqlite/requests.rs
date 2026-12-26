use async_trait::async_trait;
use sqlx::SqlitePool;

use super::map_sqlx;
use super::rows::RequestRow;
use crate::models::MediaRequest;
use crate::repositories::{RepositoryError, RequestFields, RequestRepository};

pub struct SqliteRequestRepository {
    pool: SqlitePool,
}

impl SqliteRequestRepository {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl RequestRepository for SqliteRequestRepository {
    async fn history_id(&self) -> Result<String, RepositoryError> {
        let history_id = sqlx::query_scalar::<_, String>(
            "SELECT history_id FROM media_request_meta WHERE singleton = 1",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;

        history_id.ok_or_else(|| {
            RepositoryError::Internal(anyhow::anyhow!("request history id is missing"))
        })
    }

    async fn list(&self) -> Result<Vec<MediaRequest>, RepositoryError> {
        let rows = sqlx::query_as::<_, RequestRow>(
            "SELECT id, version, kind, title, year, service_id, remote_id, status, note, added, created_at, updated_at FROM media_requests ORDER BY id DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;

        Ok(rows.into_iter().map(MediaRequest::from).collect())
    }

    async fn get(&self, id: i64) -> Result<Option<MediaRequest>, RepositoryError> {
        let row = sqlx::query_as::<_, RequestRow>(
            "SELECT id, version, kind, title, year, service_id, remote_id, status, note, added, created_at, updated_at FROM media_requests WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;

        Ok(row.map(MediaRequest::from))
    }

    async fn create(
        &self,
        fields: RequestFields,
        now: &str,
    ) -> Result<MediaRequest, RepositoryError> {
        let row = sqlx::query_as::<_, RequestRow>(
            "INSERT INTO media_requests (version, kind, title, year, service_id, remote_id, status, note, added, created_at, updated_at)
             VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             RETURNING id, version, kind, title, year, service_id, remote_id, status, note, added, created_at, updated_at",
        )
        .bind(fields.kind)
        .bind(fields.title)
        .bind(fields.year)
        .bind(fields.service_id)
        .bind(fields.remote_id)
        .bind(fields.status)
        .bind(fields.note)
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
        fields: RequestFields,
        expected_version: i64,
        updated_at: &str,
    ) -> Result<Option<MediaRequest>, RepositoryError> {
        let row = sqlx::query_as::<_, RequestRow>(
            "UPDATE media_requests
             SET version = version + 1,
                 kind = ?,
                 title = ?,
                 year = ?,
                 service_id = ?,
                 remote_id = ?,
                 status = ?,
                 note = ?,
                 updated_at = ?
             WHERE id = ? AND version = ?
             RETURNING id, version, kind, title, year, service_id, remote_id, status, note, added, created_at, updated_at",
        )
        .bind(fields.kind)
        .bind(fields.title)
        .bind(fields.year)
        .bind(fields.service_id)
        .bind(fields.remote_id)
        .bind(fields.status)
        .bind(fields.note)
        .bind(updated_at)
        .bind(id)
        .bind(expected_version)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;

        Ok(row.map(MediaRequest::from))
    }

    async fn delete(&self, id: i64) -> Result<bool, RepositoryError> {
        let result = sqlx::query("DELETE FROM media_requests WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;

        Ok(result.rows_affected() > 0)
    }

    async fn delete_if_version(&self, id: i64, version: i64) -> Result<bool, RepositoryError> {
        let result = sqlx::query("DELETE FROM media_requests WHERE id = ? AND version = ?")
            .bind(id)
            .bind(version)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;

        Ok(result.rows_affected() > 0)
    }
}
