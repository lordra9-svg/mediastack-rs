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

struct AdmissionLease {
    permit: std::sync::Mutex<Option<tokio::sync::OwnedSemaphorePermit>>,
    released: tokio::sync::Notify,
}

impl AdmissionLease {
    fn new(permit: tokio::sync::OwnedSemaphorePermit) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            permit: std::sync::Mutex::new(Some(permit)),
            released: tokio::sync::Notify::new(),
        })
    }

    fn release(&self) {
        let permit = self.permit.lock().ok().and_then(|mut guard| guard.take());
        if permit.is_some() {
            drop(permit);
            self.released.notify_one();
        }
    }
}

struct AdmissionHandle(std::sync::Arc<AdmissionLease>);

impl Drop for AdmissionHandle {
    fn drop(&mut self) {
        self.0.release();
    }
}

enum LibraryDeliveryState {
    Active {
        receiver: tokio::sync::mpsc::Receiver<Result<Bytes, std::io::Error>>,
        deadline: tokio::time::Instant,
        _admission: AdmissionHandle,
    },
    Done,
}

fn delivery_timeout_error() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "library response delivery timed out",
    )
}

pub async fn library(
    State(state): State<AppState>,
    Query(query): Query<LibraryQuery>,
) -> Result<Response, ApiError> {
    let (response, admission) = state
        .registry
        .library(query.kind.as_deref(), query.query.as_deref())
        .await?;
    let body = Bytes::from(
        serde_json::to_vec(&response)
            .map_err(|error| ApiError::from(ServiceError::Internal(anyhow::Error::new(error))))?,
    );
    let lease = AdmissionLease::new(admission);
    let deadline = tokio::time::Instant::now() + LIBRARY_DELIVERY_TIMEOUT;
    let timer_lease = lease.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {}
            _ = timer_lease.released.notified() => return,
        }
        timer_lease.release();
    });
    let (sender, receiver) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(1);
    tokio::spawn(async move {
        let mut offset = 0usize;
        while offset < body.len() {
            let end = (offset + LIBRARY_DELIVERY_CHUNK).min(body.len());
            let chunk = Bytes::copy_from_slice(&body[offset..end]);
            match tokio::time::timeout_at(deadline, sender.send(Ok(chunk))).await {
                Ok(Ok(())) => offset = end,
                Ok(Err(_)) => return,
                Err(_) => {
                    let _ = sender.try_send(Err(delivery_timeout_error()));
                    return;
                }
            }
        }
    });
    let stream = futures_util::stream::unfold(
        LibraryDeliveryState::Active {
            receiver,
            deadline,
            _admission: AdmissionHandle(lease),
        },
        |state| async move {
            match state {
                LibraryDeliveryState::Done => None,
                LibraryDeliveryState::Active {
                    mut receiver,
                    deadline,
                    _admission: admission,
                } => tokio::select! {
                    biased;
                    _ = tokio::time::sleep_until(deadline) => Some((
                        Err(delivery_timeout_error()),
                        LibraryDeliveryState::Done,
                    )),
                    item = receiver.recv() => item.map(|item| (
                        item,
                        LibraryDeliveryState::Active {
                            receiver,
                            deadline,
                            _admission: admission,
                        },
                    )),
                },
            }
        },
    );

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
