use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};

use crate::AppState;
use crate::api::dto::ServiceResourceInput;
use crate::api::service_resource::ServiceResource;
use crate::error::ApiError;
use crate::services::registry::ServiceTestResult;
use serde::Deserialize;

pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<ServiceResource>>, ApiError> {
    let services = state.registry.list().await?;
    let resources = services.iter().map(ServiceResource::from_service).collect();

    Ok(Json(resources))
}

pub async fn get(
    Path(id): Path<i64>,
    State(state): State<AppState>,
) -> Result<Json<ServiceResource>, ApiError> {
    let service = state.registry.get(id).await?;

    Ok(Json(ServiceResource::from_service(&service)))
}

#[allow(clippy::type_complexity)]
pub async fn create(
    State(state): State<AppState>,
    Json(input): Json<ServiceResourceInput>,
) -> Result<
    (
        StatusCode,
        [(header::HeaderName, String); 1],
        Json<ServiceResource>,
    ),
    ApiError,
> {
    let service = state.registry.create(input.into_input()).await?;
    let location = format!("/api/v1/service/{}", service.id);

    Ok((
        StatusCode::CREATED,
        [(header::LOCATION, location)],
        Json(ServiceResource::from_service(&service)),
    ))
}

#[allow(clippy::type_complexity)]
pub async fn update(
    Path(id): Path<i64>,
    State(state): State<AppState>,
    Json(input): Json<ServiceResourceInput>,
) -> Result<
    (
        StatusCode,
        [(header::HeaderName, String); 1],
        Json<ServiceResource>,
    ),
    ApiError,
> {
    let service = state.registry.update(id, input.into_input()).await?;
    let location = format!("/api/v1/service/{}", service.id);

    Ok((
        StatusCode::ACCEPTED,
        [(header::LOCATION, location)],
        Json(ServiceResource::from_service(&service)),
    ))
}

#[derive(Debug, Deserialize)]
pub struct DeleteQuery {
    pub version: Option<i64>,
}

pub async fn delete(
    Path(id): Path<i64>,
    Query(query): Query<DeleteQuery>,
    State(state): State<AppState>,
) -> Result<StatusCode, ApiError> {
    state.registry.delete(id, query.version).await?;

    Ok(StatusCode::OK)
}

pub async fn test_config(
    State(state): State<AppState>,
    Json(input): Json<ServiceResourceInput>,
) -> Result<Json<ServiceTestResult>, ApiError> {
    let result = state.registry.test_config(input.into_input()).await?;

    Ok(Json(result))
}
