use axum::Json;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use crate::AppState;
use crate::error::ApiError;
use crate::services::{AuthStatus, AuthUser, ServiceError};

pub const API_KEY_HEADER: &str = "x-api-key";

#[derive(Debug, Deserialize)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

pub async fn status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AuthStatus>, ApiError> {
    let token = cookie_token(&headers);

    Ok(Json(state.auth.status(token.as_deref()).await?))
}

pub async fn setup(
    State(state): State<AppState>,
    Json(credentials): Json<Credentials>,
) -> Result<Response, ApiError> {
    let (user, token) = state
        .auth
        .setup(&credentials.username, &credentials.password)
        .await?;

    let cookie = session_cookie(&token, state.auth.secure_cookies());

    Ok((
        StatusCode::CREATED,
        [(header::SET_COOKIE, cookie)],
        Json(user),
    )
        .into_response())
}

pub async fn login(
    State(state): State<AppState>,
    Json(credentials): Json<Credentials>,
) -> Result<Response, ApiError> {
    let (user, token) = state
        .auth
        .login(&credentials.username, &credentials.password)
        .await?;

    let cookie = session_cookie(&token, state.auth.secure_cookies());

    Ok((StatusCode::OK, [(header::SET_COOKIE, cookie)], Json(user)).into_response())
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if let Some(token) = cookie_token(&headers) {
        state.auth.logout(&token).await?;
    }

    let cookie = clear_cookie(state.auth.secure_cookies());

    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response())
}

pub async fn me(user: axum::Extension<AuthUser>) -> Json<AuthUser> {
    Json(user.0)
}

pub async fn require_auth(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    if let Some(api_key) = request
        .headers()
        .get(API_KEY_HEADER)
        .and_then(|value| value.to_str().ok())
    {
        match state.auth.authenticate_api_key(api_key).await {
            Ok(true) => return next.run(request).await,
            Ok(false) => {}
            Err(error) => return ApiError::from(error).into_response(),
        }
    }

    if let Some(token) = cookie_token(request.headers()) {
        match state.auth.authenticate(&token).await {
            Ok(Some(user)) => {
                request.extensions_mut().insert(user);
                return next.run(request).await;
            }
            Ok(None) => {}
            Err(error) => return ApiError::from(error).into_response(),
        }
    }

    ApiError::from(ServiceError::Unauthorized(
        "authentication required".to_string(),
    ))
    .into_response()
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;

    cookies.split(';').find_map(|cookie| {
        let (name, value) = cookie.trim().split_once('=')?;

        if name == crate::services::auth::SESSION_COOKIE {
            Some(value.to_string())
        } else {
            None
        }
    })
}

fn session_cookie(token: &str, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };

    format!(
        "{}={}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}{}",
        crate::services::auth::SESSION_COOKIE,
        token,
        60 * 60 * 24 * 7,
        secure
    )
}

fn clear_cookie(secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };

    format!(
        "{}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{}",
        crate::services::auth::SESSION_COOKIE,
        secure
    )
}
