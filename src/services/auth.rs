use std::sync::Arc;

use argon2::Argon2;
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use rand::RngCore;
use serde::Serialize;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::OnceCell;

use super::ServiceError;
use crate::repositories::auth::{AUTH_REVISION_SETTING, AuthRepository, NewUser, UserRecord};

const SESSION_DAYS: i64 = 7;
pub const SESSION_COOKIE: &str = "mediastack_session";
const API_KEY_SETTING: &str = "auth.api_key";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthUser {
    pub id: i64,
    pub identifier: String,
    pub username: String,
}

#[derive(Debug, Clone)]
pub struct AuthenticatedSession {
    pub session_id: i64,
    pub user: AuthUser,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub setup_required: bool,
    pub authenticated: bool,
    pub auth_revision: i64,
    pub session_id: Option<i64>,
}

pub struct AuthService {
    repository: Arc<dyn AuthRepository>,
    api_key: OnceCell<String>,
    secure_cookies: bool,
    auth_lock: tokio::sync::Mutex<()>,
}

impl AuthService {
    pub fn new(
        repository: Arc<dyn AuthRepository>,
        configured_api_key: Option<String>,
        secure_cookies: bool,
    ) -> Self {
        let api_key = OnceCell::new();

        if let Some(value) = api_key_value(configured_api_key) {
            let _ = api_key.set(value);
        }

        Self {
            repository,
            api_key,
            secure_cookies,
            auth_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn secure_cookies(&self) -> bool {
        self.secure_cookies
    }

    pub async fn status(&self, token: Option<&str>) -> Result<AuthStatus, ServiceError> {
        let setup_required = self.repository.count_users().await? == 0;
        let session = match token {
            Some(token) => self.authenticate_session(token).await?,
            None => None,
        };
        let authenticated = session.is_some();
        let session_id = session.map(|session| session.session_id);
        let auth_revision = self.auth_revision().await?;

        Ok(AuthStatus {
            setup_required,
            authenticated,
            auth_revision,
            session_id,
        })
    }

    pub async fn setup(
        &self,
        username: &str,
        password: &str,
        expected_revision: Option<i64>,
    ) -> Result<(AuthUser, String, i64), ServiceError> {
        let _guard = self.auth_lock.lock().await;

        if self.repository.count_users().await? > 0 {
            return Err(ServiceError::Conflict(
                "initial setup has already been completed".to_string(),
            ));
        }

        self.check_revision(expected_revision).await?;
        let username = validate_username(username)?;
        validate_password(password)?;

        let user = self.create_user(&username, password).await?;
        let revision = self.auth_revision().await?;
        let token = self.create_session(user.id).await?;

        Ok((user, token, revision))
    }

    pub async fn login(
        &self,
        username: &str,
        password: &str,
        expected_revision: Option<i64>,
    ) -> Result<(AuthUser, String, i64), ServiceError> {
        let user = self
            .repository
            .find_user_by_username(username.trim())
            .await?
            .ok_or_else(|| {
                ServiceError::Unauthorized("invalid username or password".to_string())
            })?;

        if !verify_password(&user.password_hash, password) {
            return Err(ServiceError::Unauthorized(
                "invalid username or password".to_string(),
            ));
        }

        let _guard = self.auth_lock.lock().await;
        self.check_revision(expected_revision).await?;
        let revision = self.auth_revision().await?;
        let auth_user = AuthUser::from(user.clone());
        let token = self.create_session(user.id).await?;

        Ok((auth_user, token, revision))
    }

    pub async fn authenticate(&self, token: &str) -> Result<Option<AuthUser>, ServiceError> {
        Ok(self
            .authenticate_session(token)
            .await?
            .map(|session| session.user))
    }

    pub async fn authenticate_session(
        &self,
        token: &str,
    ) -> Result<Option<AuthenticatedSession>, ServiceError> {
        if token.is_empty() {
            return Ok(None);
        }

        let now = now_rfc3339();
        let session = self
            .repository
            .find_session_by_token_hash(&hash_token(token), &now)
            .await?;

        Ok(session.map(|session| AuthenticatedSession {
            session_id: session.session_id,
            user: session.user.into(),
        }))
    }

    pub async fn logout(&self, token: &str) -> Result<bool, ServiceError> {
        if token.is_empty() {
            return Ok(false);
        }

        let _guard = self.auth_lock.lock().await;
        if self.authenticate(token).await?.is_none() {
            return Ok(false);
        }
        let next_revision = self
            .auth_revision()
            .await?
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("auth revision overflowed"))?;
        self.repository
            .delete_all_sessions_and_set_revision(next_revision)
            .await?;

        Ok(true)
    }

    pub async fn current_revision(&self) -> Result<i64, ServiceError> {
        self.auth_revision().await
    }

    async fn auth_revision(&self) -> Result<i64, ServiceError> {
        let value = self.repository.get_setting(AUTH_REVISION_SETTING).await?;
        match value {
            Some(value) => value
                .parse::<i64>()
                .map_err(|_| anyhow::anyhow!("stored auth revision is invalid").into()),
            None => Ok(0),
        }
    }

    async fn check_revision(&self, expected: Option<i64>) -> Result<(), ServiceError> {
        if let Some(expected) = expected
            && expected != self.auth_revision().await?
        {
            return Err(ServiceError::Conflict(
                "sign-in state changed; reload and sign in again".to_string(),
            ));
        }
        Ok(())
    }

    pub async fn api_key(&self) -> Result<String, ServiceError> {
        let key = self
            .api_key
            .get_or_try_init(|| async {
                if let Some(value) = self.repository.get_setting(API_KEY_SETTING).await? {
                    return Ok::<String, ServiceError>(value);
                }

                let key = generate_token();
                self.repository.set_setting(API_KEY_SETTING, &key).await?;
                tracing::warn!(
                    api_key = %key,
                    "generated API key; use the X-Api-Key header for automation"
                );

                Ok(key)
            })
            .await?;

        Ok(key.clone())
    }

    pub async fn authenticate_api_key(&self, provided: &str) -> Result<bool, ServiceError> {
        let expected = self.api_key().await?;

        Ok(!provided.is_empty() && constant_time_eq(provided.as_bytes(), expected.as_bytes()))
    }

    async fn create_user(&self, username: &str, password: &str) -> Result<AuthUser, ServiceError> {
        let now = now_rfc3339();
        let user = self
            .repository
            .insert_user(NewUser {
                identifier: uuid::Uuid::new_v4().to_string(),
                username: username.to_string(),
                password_hash: hash_password(password)?,
                created_at: now.clone(),
                updated_at: now,
            })
            .await?;

        Ok(user.into())
    }

    async fn create_session(&self, user_id: i64) -> Result<String, ServiceError> {
        let token = generate_token();
        let now = OffsetDateTime::now_utc();
        let expires_at = (now + time::Duration::days(SESSION_DAYS))
            .format(&Rfc3339)
            .unwrap_or_default();
        let now = now.format(&Rfc3339).unwrap_or_default();

        self.repository.delete_expired_sessions(&now).await?;
        self.repository
            .create_session(&hash_token(&token), user_id, &expires_at, &now)
            .await?;

        Ok(token)
    }
}

impl From<UserRecord> for AuthUser {
    fn from(user: UserRecord) -> Self {
        Self {
            id: user.id,
            identifier: user.identifier,
            username: user.username,
        }
    }
}

fn api_key_value(api_key: Option<String>) -> Option<String> {
    api_key
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            std::env::var("MEDIASTACK_RS_API_KEY")
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        })
}

fn validate_username(username: &str) -> Result<String, ServiceError> {
    let username = username.trim();

    if username.len() < 3 || username.len() > 64 {
        return Err(ServiceError::BadRequest(
            "username must be between 3 and 64 characters".to_string(),
        ));
    }

    if username.chars().any(char::is_whitespace) {
        return Err(ServiceError::BadRequest(
            "username must not contain whitespace".to_string(),
        ));
    }

    Ok(username.to_string())
}

fn validate_password(password: &str) -> Result<(), ServiceError> {
    if password.len() < 8 || password.len() > 1024 {
        return Err(ServiceError::BadRequest(
            "password must be between 8 and 1024 characters".to_string(),
        ));
    }

    Ok(())
}

fn hash_password(password: &str) -> Result<String, ServiceError> {
    let salt = SaltString::generate(&mut OsRng);

    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| ServiceError::Internal(anyhow::anyhow!(error.to_string())))
}

fn verify_password(password_hash: &str, password: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(password_hash) else {
        return false;
    };

    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }

    let mut difference = 0u8;

    for (a, b) in left.iter().zip(right.iter()) {
        difference |= a ^ b;
    }

    difference == 0
}

fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default()
}
