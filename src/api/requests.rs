use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};

use crate::AppState;
use crate::error::ApiError;
use crate::models::{MediaRequest, RequestQueue};
use crate::services::RequestInput;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestPayload {
    pub history_id: Option<String>,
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

pub async fn list(State(state): State<AppState>) -> Result<Json<RequestQueue>, ApiError> {
    let queue = state.requests.list().await?;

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
    Json(payload): Json<RequestPayload>,
) -> Result<
    (
        StatusCode,
        [(header::HeaderName, String); 1],
        Json<MediaRequest>,
    ),
    ApiError,
> {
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
    Json(payload): Json<RequestPayload>,
) -> Result<
    (
        StatusCode,
        [(header::HeaderName, String); 1],
        Json<MediaRequest>,
    ),
    ApiError,
> {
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
}

pub async fn delete(
    Path(id): Path<i64>,
    Query(query): Query<DeleteQuery>,
    State(state): State<AppState>,
) -> Result<StatusCode, ApiError> {
    state
        .requests
        .delete(id, query.version, query.history_id.as_deref())
        .await?;

    Ok(StatusCode::OK)
}
