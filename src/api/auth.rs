use axum::Json;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use servarr_auth::{
    clear_session_cookie, scoped_session_cookie_name, session_cookie, session_cookie_value,
};

use crate::AppState;
use crate::error::ApiError;
use crate::services::{AuthStatus, AuthUser, ServiceError};

pub const API_KEY_HEADER: &str = "x-api-key";

#[derive(Debug, Clone)]
pub enum AuthPrincipal {
    Session { session_id: i64 },
    ApiKey,
}

#[derive(Debug, Deserialize)]
pub struct Credentials {
    pub username: String,
    pub password: String,
    #[serde(default, rename = "authRevision")]
    pub auth_revision: Option<i64>,
}

pub async fn status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AuthStatus>, ApiError> {
    let revision = state.auth.current_revision().await?;
    let token = cookie_token(&headers, revision);

    Ok(Json(state.auth.status(token.as_deref()).await?))
}

pub async fn setup(
    State(state): State<AppState>,
    Json(credentials): Json<Credentials>,
) -> Result<Response, ApiError> {
    let (user, token, revision) = state
        .auth
        .setup(
            &credentials.username,
            &credentials.password,
            credentials.auth_revision,
        )
        .await?;

    let cookie = session_cookie(
        &scoped_session_cookie_name(crate::services::auth::SESSION_COOKIE, revision),
        &token,
        state.auth.secure_cookies(),
    );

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
    let (user, token, revision) = state
        .auth
        .login(
            &credentials.username,
            &credentials.password,
            credentials.auth_revision,
        )
        .await?;

    let cookie = session_cookie(
        &scoped_session_cookie_name(crate::services::auth::SESSION_COOKIE, revision),
        &token,
        state.auth.secure_cookies(),
    );

    Ok((StatusCode::OK, [(header::SET_COOKIE, cookie)], Json(user)).into_response())
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if !same_origin(&headers) {
        return Err(ApiError::Forbidden(
            "cross-origin logout is not allowed".to_string(),
        ));
    }

    let revision = state.auth.current_revision().await?;
    if let Some((name, token)) = cookie_pair(&headers, revision)
        && state.auth.logout(&token).await?
    {
        let cookie = clear_session_cookie(&name, state.auth.secure_cookies());
        return Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response());
    }

    Ok(StatusCode::NO_CONTENT.into_response())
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
            Ok(true) => {
                request.extensions_mut().insert(AuthPrincipal::ApiKey);
                return next.run(request).await;
            }
            Ok(false) => {}
            Err(error) => return ApiError::from(error).into_response(),
        }
    }

    let revision = match state.auth.current_revision().await {
        Ok(revision) => revision,
        Err(error) => return ApiError::from(error).into_response(),
    };
    if let Some(token) = cookie_token(request.headers(), revision) {
        match state.auth.authenticate_session(&token).await {
            Ok(Some(session)) => {
                if !is_safe_method(request.method()) && !same_origin(request.headers()) {
                    return ApiError::Forbidden("cross-origin request is not allowed".to_string())
                        .into_response();
                }
                request.extensions_mut().insert(AuthPrincipal::Session {
                    session_id: session.session_id,
                });
                request.extensions_mut().insert(session.user);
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

fn cookie_token(headers: &HeaderMap, revision: i64) -> Option<String> {
    cookie_pair(headers, revision).map(|(_, value)| value)
}

fn cookie_pair(headers: &HeaderMap, revision: i64) -> Option<(String, String)> {
    let name = scoped_session_cookie_name(crate::services::auth::SESSION_COOKIE, revision);
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;

    session_cookie_value(cookies, &name).map(|value| (name, value.to_string()))
}

fn is_safe_method(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn same_origin(headers: &HeaderMap) -> bool {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok());
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());

    servarr_auth::same_origin(origin, host)
}
