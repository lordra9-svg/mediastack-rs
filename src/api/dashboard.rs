use axum::Json;
use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use crate::AppState;
use crate::error::ApiError;
use crate::models::{ServiceStatus, UnifiedSearchResult};
use crate::services::ServiceError;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchQuery {
    pub query: Option<String>,
    pub limit: Option<u32>,
}

pub async fn status(State(state): State<AppState>) -> Result<Json<Vec<ServiceStatus>>, ApiError> {
    let statuses = state.registry.status().await?;

    Ok(Json(statuses))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryQuery {
    pub kind: Option<String>,
    pub query: Option<String>,
}

pub async fn library(
    State(state): State<AppState>,
    Query(query): Query<LibraryQuery>,
) -> Result<Response, ApiError> {
    let (groups, _admission) = state
        .registry
        .library(query.kind.as_deref(), query.query.as_deref())
        .await?;
    let body = serde_json::to_vec(&groups)
        .map_err(|error| ApiError::from(ServiceError::Internal(anyhow::Error::new(error))))?;

    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        body,
    )
        .into_response())
}

pub async fn search(
    State(state): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Vec<UnifiedSearchResult>>, ApiError> {
    let results = state
        .registry
        .search(query.query.as_deref(), query.limit)
        .await?;

    Ok(Json(results))
}
