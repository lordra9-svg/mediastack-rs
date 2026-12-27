use std::time::Duration;

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use crate::AppState;
use crate::api::auth::AuthPrincipal;
use crate::error::ApiError;
use crate::models::{ServiceStatus, UnifiedSearchResult};
use crate::services::{LibraryItemUpdate, ServiceError, ValidationError};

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

struct DeliveryLease {
    inner: std::sync::Mutex<DeliveryInner>,
    released: tokio::sync::Notify,
}

struct DeliveryInner {
    body: Option<Bytes>,
    permit: Option<tokio::sync::OwnedSemaphorePermit>,
    released: bool,
    complete: bool,
}

enum DeliveryChunk {
    Chunk(Bytes),
    Finished,
    Released,
}

impl DeliveryLease {
    fn new(body: Bytes, permit: tokio::sync::OwnedSemaphorePermit) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            inner: std::sync::Mutex::new(DeliveryInner {
                body: Some(body),
                permit: Some(permit),
                released: false,
                complete: false,
            }),
            released: tokio::sync::Notify::new(),
        })
    }

    fn take_chunk(&self, offset: &mut usize) -> DeliveryChunk {
        let Ok(mut inner) = self.inner.lock() else {
            return DeliveryChunk::Released;
        };
        let (chunk, finished) = match inner.body.as_ref() {
            None if inner.complete => return DeliveryChunk::Finished,
            None if inner.released => return DeliveryChunk::Released,
            None => return DeliveryChunk::Finished,
            Some(body) if *offset >= body.len() => return DeliveryChunk::Finished,
            Some(body) => {
                let end = (*offset + LIBRARY_DELIVERY_CHUNK).min(body.len());
                let chunk = Bytes::copy_from_slice(&body[*offset..end]);
                *offset = end;
                (chunk, end == body.len())
            }
        };
        if finished {
            inner.body = None;
            inner.complete = true;
        }
        DeliveryChunk::Chunk(chunk)
    }

    fn is_complete(&self) -> bool {
        self.inner
            .lock()
            .map(|inner| inner.complete)
            .unwrap_or(false)
    }

    fn release(&self) {
        let (body, permit) = match self.inner.lock() {
            Ok(mut inner) => {
                inner.released = true;
                (inner.body.take(), inner.permit.take())
            }
            Err(_) => return,
        };
        let had_resources = body.is_some() || permit.is_some();
        drop(body);
        drop(permit);
        if had_resources {
            self.released.notify_one();
        }
    }
}

struct DeliveryHandle(std::sync::Arc<DeliveryLease>);

impl DeliveryHandle {
    fn take_chunk(&self, offset: &mut usize) -> DeliveryChunk {
        self.0.take_chunk(offset)
    }

    fn is_complete(&self) -> bool {
        self.0.is_complete()
    }
}

impl Drop for DeliveryHandle {
    fn drop(&mut self) {
        self.0.release();
    }
}

enum LibraryDeliveryState {
    Active {
        lease: DeliveryHandle,
        offset: usize,
        deadline: tokio::time::Instant,
    },
    Done,
}

fn delivery_timeout_error() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "library response delivery timed out",
    )
}

fn leased_json_body<T: serde::Serialize>(
    value: &T,
    admission: tokio::sync::OwnedSemaphorePermit,
) -> Result<Body, ApiError> {
    let body = Bytes::from(
        serde_json::to_vec(value)
            .map_err(|error| ApiError::from(ServiceError::Internal(anyhow::Error::new(error))))?,
    );
    let deadline = tokio::time::Instant::now() + LIBRARY_DELIVERY_TIMEOUT;
    let lease = DeliveryLease::new(body, admission);
    let timer_lease = lease.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {}
            _ = timer_lease.released.notified() => return,
        }
        timer_lease.release();
    });
    let stream = futures_util::stream::unfold(
        LibraryDeliveryState::Active {
            lease: DeliveryHandle(lease),
            offset: 0,
            deadline,
        },
        |state| async move {
            match state {
                LibraryDeliveryState::Done => None,
                LibraryDeliveryState::Active {
                    lease,
                    mut offset,
                    deadline,
                } => {
                    if lease.is_complete() {
                        return None;
                    }
                    if tokio::time::Instant::now() >= deadline {
                        return Some((Err(delivery_timeout_error()), LibraryDeliveryState::Done));
                    }
                    match lease.take_chunk(&mut offset) {
                        DeliveryChunk::Chunk(chunk) => Some((
                            Ok(chunk),
                            LibraryDeliveryState::Active {
                                lease,
                                offset,
                                deadline,
                            },
                        )),
                        DeliveryChunk::Finished => None,
                        DeliveryChunk::Released => {
                            Some((Err(delivery_timeout_error()), LibraryDeliveryState::Done))
                        }
                    }
                }
            }
        },
    );
    Ok(Body::from_stream(stream))
}

pub async fn library(
    State(state): State<AppState>,
    Query(query): Query<LibraryQuery>,
) -> Result<Response, ApiError> {
    let (response, admission) = state
        .registry
        .library(query.kind.as_deref(), query.query.as_deref())
        .await?;
    let body = leased_json_body(&response, admission)?;

    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        body,
    )
        .into_response())
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItemUpdatePayload {
    pub version: Option<i64>,
    pub monitored: Option<bool>,
    pub session_id: Option<i64>,
}

impl From<LibraryItemUpdatePayload> for LibraryItemUpdate {
    fn from(payload: LibraryItemUpdatePayload) -> Self {
        Self {
            version: payload.version,
            monitored: payload.monitored,
        }
    }
}

fn ensure_library_session(
    principal: &AuthPrincipal,
    expected_session_id: Option<i64>,
) -> Result<(), ServiceError> {
    let AuthPrincipal::Session { session_id } = principal else {
        return Ok(());
    };
    let Some(expected_session_id) = expected_session_id else {
        return Err(ServiceError::Validation(vec![ValidationError::new(
            "sessionId",
            "Session id is required; reload the library item",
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
            "browser session changed; reload the library item and try again".to_string(),
        ));
    }
    Ok(())
}

pub async fn library_item(
    Path((service_id, remote_id)): Path<(i64, i64)>,
    State(state): State<AppState>,
) -> Result<Response, ApiError> {
    let (item, admission) = state.registry.library_detail(service_id, remote_id).await?;
    let body = leased_json_body(&item, admission)?;

    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        body,
    )
        .into_response())
}

pub async fn update_library_item(
    Path((service_id, remote_id)): Path<(i64, i64)>,
    State(state): State<AppState>,
    Extension(principal): Extension<AuthPrincipal>,
    Json(payload): Json<LibraryItemUpdatePayload>,
) -> Result<Response, ApiError> {
    ensure_library_session(&principal, payload.session_id)?;
    let (item, admission) = state
        .registry
        .update_library_item(service_id, remote_id, payload.into())
        .await?;
    let body = leased_json_body(&item, admission)?;
    let location = format!("/api/v1/library/{service_id}/{remote_id}");
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(
        header::LOCATION,
        HeaderValue::from_str(&location).map_err(|_| {
            ApiError::from(ServiceError::Internal(anyhow::anyhow!(
                "invalid library item location header"
            )))
        })?,
    );

    Ok((StatusCode::ACCEPTED, headers, body).into_response())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_lease_releases_body_and_permit_once() {
        let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
        let permit = semaphore.clone().try_acquire_owned().unwrap();
        let body = Bytes::from(vec![b'x'; LIBRARY_DELIVERY_CHUNK + 10]);
        let lease = DeliveryLease::new(body, permit);
        let mut offset = 0;
        let first = match lease.take_chunk(&mut offset) {
            DeliveryChunk::Chunk(chunk) => chunk,
            _ => panic!("expected chunk"),
        };
        assert_eq!(first.len(), LIBRARY_DELIVERY_CHUNK);
        assert!(semaphore.clone().try_acquire_owned().is_err());
        lease.release();
        assert!(semaphore.clone().try_acquire_owned().is_ok());
        assert!(lease.inner.lock().unwrap().body.is_none());
        lease.release();
        assert!(semaphore.clone().try_acquire_owned().is_ok());
    }

    #[test]
    fn delivery_lease_clears_unread_body_at_release() {
        let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
        let permit = semaphore.clone().try_acquire_owned().unwrap();
        let lease = DeliveryLease::new(Bytes::from_static(b"unread"), permit);
        assert!(lease.inner.lock().unwrap().body.is_some());
        lease.release();
        assert!(lease.inner.lock().unwrap().body.is_none());
        assert!(matches!(lease.take_chunk(&mut 0), DeliveryChunk::Released));
        assert!(semaphore.clone().try_acquire_owned().is_ok());
    }

    #[test]
    fn delivery_lease_keeps_completed_body_finished_after_release() {
        let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
        let permit = semaphore.clone().try_acquire_owned().unwrap();
        let lease = DeliveryLease::new(Bytes::from_static(b"done"), permit);
        let mut offset = 0;
        assert!(matches!(
            lease.take_chunk(&mut offset),
            DeliveryChunk::Chunk(_)
        ));
        assert!(lease.is_complete());
        lease.release();
        assert!(matches!(
            lease.take_chunk(&mut offset),
            DeliveryChunk::Finished
        ));
        assert!(semaphore.clone().try_acquire_owned().is_ok());
    }
}
