use std::time::Duration;

use axum::Json;
use axum::body::{Body, Bytes};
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

const LIBRARY_DELIVERY_TIMEOUT: Duration = Duration::from_secs(30);
const LIBRARY_DELIVERY_CHUNK: usize = 64 * 1024;

pub async fn library(
    State(state): State<AppState>,
    Query(query): Query<LibraryQuery>,
) -> Result<Response, ApiError> {
    let (groups, admission) = state
        .registry
        .library(query.kind.as_deref(), query.query.as_deref())
        .await?;
    let body = Bytes::from(
        serde_json::to_vec(&groups)
            .map_err(|error| ApiError::from(ServiceError::Internal(anyhow::Error::new(error))))?,
    );
    let (sender, receiver) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(1);
    tokio::spawn(async move {
        let _admission = admission;
        let delivery = async {
            let mut offset = 0usize;
            while offset < body.len() {
                let end = (offset + LIBRARY_DELIVERY_CHUNK).min(body.len());
                if sender.send(Ok(body.slice(offset..end))).await.is_err() {
                    return;
                }
                offset = end;
            }
        };
        let _ = tokio::time::timeout(LIBRARY_DELIVERY_TIMEOUT, delivery).await;
    });
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|item| (item, receiver))
    });

    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        Body::from_stream(stream),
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
