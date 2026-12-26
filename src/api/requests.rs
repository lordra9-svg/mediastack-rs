use axum::Json;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{StatusCode, header};

use crate::AppState;
use crate::api::auth::AuthPrincipal;
use crate::error::ApiError;
use crate::models::{MediaRequest, RequestQueue};
use crate::services::{RequestInput, ServiceError, ValidationError};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestPayload {
    pub history_id: Option<String>,
    pub session_id: Option<i64>,
    pub version: Option<i64>,
    pub kind: String,
    pub title: String,
    pub year: Option<i32>,
    pub service_id: Option<i64>,
    pub remote_id: Option<i64>,
    pub status: Option<String>,
    pub note: Option<String>,
}

impl From<RequestPayload> for RequestInput {
    fn from(payload: RequestPayload) -> Self {
        Self {
            history_id: payload.history_id,
            version: payload.version,
            kind: Some(payload.kind),
            title: Some(payload.title),
            year: payload.year,
            service_id: payload.service_id,
            remote_id: payload.remote_id,
            status: payload.status,
            note: payload.note,
        }
    }
}

pub async fn list(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthPrincipal>,
) -> Result<Json<RequestQueue>, ApiError> {
    let queue = state.requests.list(caller_session_id(&principal)).await?;

    Ok(Json(queue))
}

pub async fn get(
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<MediaRequest>, ApiError> {
    let request = state.requests.get(id).await?;

    Ok(Json(request))
}

#[allow(clippy::type_complexity)]
pub async fn create(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthPrincipal>,
    Json(payload): Json<RequestPayload>,
) -> Result<
    (
        StatusCode,
        [(header::HeaderName, String); 1],
        Json<MediaRequest>,
    ),
    ApiError,
> {
    ensure_request_session(&principal, payload.session_id)?;
    let request = state.requests.create(payload.into()).await?;
    let location = format!("/api/v1/request/{}", request.id);

    Ok((
        StatusCode::CREATED,
        [(header::LOCATION, location)],
        Json(request),
    ))
}

#[allow(clippy::type_complexity)]
pub async fn update(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Extension(principal): Extension<AuthPrincipal>,
    Json(payload): Json<RequestPayload>,
) -> Result<
    (
        StatusCode,
        [(header::HeaderName, String); 1],
        Json<MediaRequest>,
    ),
    ApiError,
> {
    ensure_request_session(&principal, payload.session_id)?;
    let request = state.requests.update(id, payload.into()).await?;
    let location = format!("/api/v1/request/{}", request.id);

    Ok((
        StatusCode::ACCEPTED,
        [(header::LOCATION, location)],
        Json(request),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteQuery {
    pub version: Option<i64>,
    pub history_id: Option<String>,
    pub session_id: Option<i64>,
}

pub async fn delete(
    Path(id): Path<i64>,
    Query(query): Query<DeleteQuery>,
    State(state): State<AppState>,
    Extension(principal): Extension<AuthPrincipal>,
) -> Result<StatusCode, ApiError> {
    ensure_request_session(&principal, query.session_id)?;
    state
        .requests
        .delete(id, query.version, query.history_id.as_deref())
        .await?;

    Ok(StatusCode::OK)
}

fn caller_session_id(principal: &AuthPrincipal) -> Option<i64> {
    match principal {
        AuthPrincipal::Session { session_id } => Some(*session_id),
        AuthPrincipal::ApiKey => None,
    }
}

fn ensure_request_session(
    principal: &AuthPrincipal,
    expected_session_id: Option<i64>,
) -> Result<(), ServiceError> {
    let AuthPrincipal::Session { session_id } = principal else {
        return Ok(());
    };
    let Some(expected_session_id) = expected_session_id else {
        return Err(ServiceError::Validation(vec![ValidationError::new(
            "sessionId",
            "Session id is required; reload the request queue",
        )]));
    };
    if expected_session_id <= 0 {
        return Err(ServiceError::Validation(vec![ValidationError::new(
            "sessionId",
            "Session id must be positive",
        )]));
    }
    if expected_session_id != *session_id {
        return Err(ServiceError::Conflict(
            "browser session changed; reload the request queue and try again".to_string(),
        ));
    }
    Ok(())
}
