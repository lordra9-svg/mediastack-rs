use async_trait::async_trait;

use super::RepositoryError;

pub const AUTH_REVISION_SETTING: &str = "auth.revision";

#[derive(Debug, Clone)]
pub struct UserRecord {
    pub id: i64,
    pub identifier: String,
    pub username: String,
    pub password_hash: String,
}

#[derive(Debug, Clone)]
pub struct SessionRecord {
    pub session_id: i64,
    pub user: UserRecord,
}

pub struct NewUser {
    pub identifier: String,
    pub username: String,
    pub password_hash: String,
    pub created_at: String,
    pub updated_at: String,
}

#[async_trait]
pub trait AuthRepository: Send + Sync {
    async fn count_users(&self) -> Result<i64, RepositoryError>;
    async fn find_user_by_username(
        &self,
        username: &str,
    ) -> Result<Option<UserRecord>, RepositoryError>;
    async fn find_user_by_id(&self, id: i64) -> Result<Option<UserRecord>, RepositoryError>;
    async fn insert_user(&self, user: NewUser) -> Result<UserRecord, RepositoryError>;
    async fn create_session(
        &self,
        token_hash: &str,
        user_id: i64,
        expires_at: &str,
        created_at: &str,
    ) -> Result<(), RepositoryError>;
    async fn find_session_by_token_hash(
        &self,
        token_hash: &str,
        now: &str,
    ) -> Result<Option<SessionRecord>, RepositoryError>;
    async fn delete_all_sessions_and_set_revision(
        &self,
        revision: i64,
    ) -> Result<(), RepositoryError>;
    async fn delete_expired_sessions(&self, now: &str) -> Result<(), RepositoryError>;
    async fn get_setting(&self, key: &str) -> Result<Option<String>, RepositoryError>;
    async fn set_setting(&self, key: &str, value: &str) -> Result<(), RepositoryError>;
}
