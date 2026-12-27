use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use http_body_util::BodyExt;
use mediastack_rs::bootstrap;
use mediastack_rs::build_app;
use mediastack_rs::db;
use serde::Deserialize;
use serde_json::{Value, json};
use tower::ServiceExt;

const API_KEY: &str = "test-api-key";

fn authed(builder: axum::http::request::Builder) -> axum::http::request::Builder {
    builder.header("x-api-key", API_KEY)
}

async fn test_app() -> Router {
    let pool = db::connect_memory().await.expect("in-memory database");

    build_app(bootstrap::sqlite_state(pool, Some(API_KEY.to_string()), false).await)
}

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("response body")
        .to_bytes();

    serde_json::from_slice(&bytes).expect("json response")
}

async fn start_mock(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock listener");
    let address = listener.local_addr().expect("mock address");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

fn header_key(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
}

async fn mock_status(State(expected): State<&'static str>, headers: HeaderMap) -> Response {
    if header_key(&headers) != Some(expected) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    Json(json!({
        "appName": "Radarr",
        "instanceName": "radarr-rs",
        "version": "0.1.0",
        "migrationVersion": 3
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
struct MockSearchQuery {
    query: Option<String>,
    limit: Option<u32>,
}

async fn mock_search(
    State(expected): State<&'static str>,
    headers: HeaderMap,
    Query(query): Query<MockSearchQuery>,
) -> Response {
    if header_key(&headers) != Some(expected) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    if query.query.as_deref().is_none_or(str::is_empty) || query.limit.is_none() {
        return (StatusCode::BAD_REQUEST, "invalid query").into_response();
    }
    Json(json!([{
        "guid": "g1",
        "title": "Matrix",
        "indexer": "Mock",
        "size": 123,
        "downloadUrl": "http://example.test/1"
    }]))
    .into_response()
}

#[derive(Clone)]
struct MockSyncState {
    expected_key: &'static str,
    calls: std::sync::Arc<tokio::sync::Mutex<Vec<Value>>>,
}

async fn mock_sync(
    State(state): State<MockSyncState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if header_key(&headers) != Some(state.expected_key) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    state.calls.lock().await.push(body);
    Json(json!({
        "syncedAt": "2026-12-27T00:00:00Z",
        "applications": [{
            "applicationId": 1,
            "name": "Sonarr",
            "implementation": "Sonarr",
            "status": "ok",
            "added": 1,
            "updated": 0,
            "removed": 0,
            "skipped": 0
        }],
        "added": 1,
        "updated": 0,
        "removed": 0,
        "skipped": 0,
        "failed": 0
    }))
    .into_response()
}

async fn mock_movies(State(expected): State<&'static str>, headers: HeaderMap) -> Response {
    if header_key(&headers) != Some(expected) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    Json(json!([
        {"id": 1, "title": "The Matrix", "year": 1999, "monitored": true, "path": "/movies/The Matrix"},
        {"id": 2, "title": "Arrival", "year": 2016, "monitored": false}
    ]))
    .into_response()
}

async fn mock_series(State(expected): State<&'static str>, headers: HeaderMap) -> Response {
    if header_key(&headers) != Some(expected) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    Json(json!([
        {"id": 10, "title": "Severance", "year": 2022, "monitored": true, "path": "/series/Severance"}
    ]))
    .into_response()
}

async fn mock_artists(State(expected): State<&'static str>, headers: HeaderMap) -> Response {
    if header_key(&headers) != Some(expected) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    Json(json!([
        {"id": 20, "artistName": "The Beatles", "monitored": true, "path": "/music/The Beatles"}
    ]))
    .into_response()
}

async fn mock_authors(State(expected): State<&'static str>, headers: HeaderMap) -> Response {
    if header_key(&headers) != Some(expected) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    Json(json!([
        {"id": 30, "name": "Frank Herbert", "monitored": true, "path": "/books/Frank Herbert"}
    ]))
    .into_response()
}

#[derive(Clone)]
struct SlowState {
    expected: &'static str,
    entered: std::sync::Arc<tokio::sync::Barrier>,
    release: std::sync::Arc<tokio::sync::Barrier>,
}

async fn mock_slow_movies(State(state): State<SlowState>, headers: HeaderMap) -> Response {
    if header_key(&headers) != Some(state.expected) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    state.entered.wait().await;
    state.release.wait().await;
    Json(json!([])).into_response()
}

#[derive(Clone)]
struct MockLibraryItemState {
    expected: &'static str,
    item: std::sync::Arc<tokio::sync::Mutex<Value>>,
    last_put: std::sync::Arc<tokio::sync::Mutex<Option<Value>>>,
    etag: Option<&'static str>,
    precondition_failed: bool,
    ignore_monitored: bool,
    get_entered: Option<std::sync::Arc<tokio::sync::Barrier>>,
    get_release: Option<std::sync::Arc<tokio::sync::Barrier>>,
    put_entered: Option<std::sync::Arc<tokio::sync::Barrier>>,
    put_release: Option<std::sync::Arc<tokio::sync::Barrier>>,
}

fn mock_library_item_state(expected: &'static str) -> MockLibraryItemState {
    MockLibraryItemState {
        expected,
        item: std::sync::Arc::new(tokio::sync::Mutex::new(json!({
            "id": 1,
            "title": "The Matrix",
            "year": 1999,
            "monitored": true,
            "path": "/movies/The Matrix",
            "overview": "A hacker learns the truth.",
            "status": "released",
            "tmdbId": 603,
            "minimumAvailability": "released"
        }))),
        last_put: std::sync::Arc::new(tokio::sync::Mutex::new(None)),
        etag: None,
        precondition_failed: false,
        ignore_monitored: false,
        get_entered: None,
        get_release: None,
        put_entered: None,
        put_release: None,
    }
}

async fn mock_movie_item(
    State(state): State<MockLibraryItemState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    if header_key(&headers) != Some(state.expected) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    if let Some(entered) = state.get_entered.as_ref() {
        entered.wait().await;
    }
    if let Some(release) = state.get_release.as_ref() {
        release.wait().await;
    }
    let item = state.item.lock().await;
    if item.get("id").and_then(Value::as_i64) != Some(id) {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let mut response = Json(item.clone()).into_response();
    if let Some(etag) = state.etag {
        response
            .headers_mut()
            .insert(header::ETAG, HeaderValue::from_static(etag));
    }
    response
}

async fn mock_movie_item_update(
    State(state): State<MockLibraryItemState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(payload): Json<Value>,
) -> Response {
    if header_key(&headers) != Some(state.expected) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    if let Some(etag) = state.etag {
        let provided = headers
            .get(header::IF_MATCH)
            .and_then(|value| value.to_str().ok());
        if etag.starts_with("W/") {
            if provided.is_some() {
                return (StatusCode::PRECONDITION_FAILED, "precondition failed").into_response();
            }
        } else if provided != Some(etag) {
            return (StatusCode::PRECONDITION_FAILED, "precondition failed").into_response();
        }
    }
    if state.precondition_failed {
        return (StatusCode::PRECONDITION_FAILED, "precondition failed").into_response();
    }
    if let Some(entered) = state.put_entered.as_ref() {
        entered.wait().await;
    }
    if let Some(release) = state.put_release.as_ref() {
        release.wait().await;
    }
    let mut item = state.item.lock().await;
    if item.get("id").and_then(Value::as_i64) != Some(id) {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let Some(monitored) = payload.get("monitored").and_then(Value::as_bool) else {
        return (StatusCode::BAD_REQUEST, "monitored required").into_response();
    };
    if payload.get("title").and_then(Value::as_str).is_none() || payload.get("tmdbId").is_none() {
        return (StatusCode::BAD_REQUEST, "full resource required").into_response();
    }
    *state.last_put.lock().await = Some(payload);
    if !state.ignore_monitored {
        item["monitored"] = Value::Bool(monitored);
    }
    (StatusCode::ACCEPTED, Json(item.clone())).into_response()
}

#[tokio::test]
async fn library_admission_budget_rejects_concurrent_overload() {
    let entered = std::sync::Arc::new(tokio::sync::Barrier::new(3));
    let release = std::sync::Arc::new(tokio::sync::Barrier::new(3));
    let mock_url = start_mock(
        Router::new()
            .route("/api/v3/movie", get(mock_slow_movies))
            .with_state(SlowState {
                expected: "secret",
                entered: entered.clone(),
                release: release.clone(),
            }),
    )
    .await;
    let app = test_app().await;
    let create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);

    let first = tokio::spawn({
        let app = app.clone();
        async move {
            app.oneshot(
                authed(Request::builder())
                    .uri("/api/v1/library")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
        }
    });
    let second = tokio::spawn({
        let app = app.clone();
        async move {
            app.oneshot(
                authed(Request::builder())
                    .uri("/api/v1/library")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
        }
    });
    entered.wait().await;
    let overload = app
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/library")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(overload.status(), StatusCode::TOO_MANY_REQUESTS);
    let body = response_json(overload).await;
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("library service is busy")
    );
    release.wait().await;
    let (first_response, second_response) = tokio::join!(first, second);
    assert_eq!(first_response.unwrap().status(), StatusCode::OK);
    assert_eq!(second_response.unwrap().status(), StatusCode::OK);
}

#[tokio::test]
async fn system_status_matches_mediastack_resource() {
    let app = test_app().await;
    let response = app
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/system/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["appName"], "MediaStack");
    assert_eq!(body["instanceName"], "mediastack-rs");
    assert_eq!(body["databaseType"], "sqLite");
    assert_eq!(body["authentication"], "forms");
    assert_eq!(body["runtimeName"], "rust");
    assert_eq!(body["migrationVersion"], 3);
    assert_eq!(body["versionedMutations"], true);
    assert_eq!(body["libraryItemMutations"], true);
    assert_eq!(body["isLinux"], cfg!(target_os = "linux"));
}

#[tokio::test]
async fn service_crud_masks_keys_and_requires_rekey_on_destination_change() {
    let app = test_app().await;
    let create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"name":"Radarr","kind":"radarr","baseUrl":"http://127.0.0.1:7878/","apiKey":"secret","priority":2}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);
    let location = create
        .headers()
        .get(header::LOCATION)
        .expect("location")
        .to_str()
        .unwrap()
        .to_string();
    let bytes = create.into_body().collect().await.unwrap().to_bytes();
    assert!(!String::from_utf8_lossy(&bytes).contains("secret"));
    let service: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(service["version"], 1);
    assert_eq!(service["name"], "Radarr");
    assert_eq!(service["kind"], "radarr");
    assert_eq!(service["baseUrl"], "http://127.0.0.1:7878");
    assert_eq!(service["apiKey"], "********");
    assert_eq!(service["enable"], true);
    assert_eq!(service["priority"], 2);
    let service_id = service["id"].as_i64().unwrap();
    assert_eq!(location, format!("/api/v1/service/{service_id}"));

    let duplicate = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"name":"radarr","kind":"radarr","baseUrl":"http://127.0.0.1:7878","apiKey":"other"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(duplicate.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(duplicate).await;
    assert!(errors.as_array().unwrap().iter().any(|error| {
        error["propertyName"] == "name"
            && error["errorMessage"] == "A service with this name already exists"
    }));

    let rename = app
        .clone()
        .oneshot(
            authed(Request::put(format!("/api/v1/service/{service_id}")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"name":"Radarr Main","apiKey":"********","priority":1}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rename.status(), StatusCode::ACCEPTED);
    let renamed = response_json(rename).await;
    assert_eq!(renamed["version"], 2);
    assert_eq!(renamed["name"], "Radarr Main");
    assert_eq!(renamed["priority"], 1);
    assert_eq!(renamed["apiKey"], "********");

    let stale = app
        .clone()
        .oneshot(
            authed(Request::put(format!("/api/v1/service/{service_id}")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"version":1,"name":"Stale","kind":"prowlarr","priority":9}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::CONFLICT);

    let invalid_version = app
        .clone()
        .oneshot(
            authed(Request::put(format!("/api/v1/service/{service_id}")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"version":0,"name":"Invalid"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_version.status(), StatusCode::BAD_REQUEST);

    let moved_without_key = app
        .clone()
        .oneshot(
            authed(Request::put(format!("/api/v1/service/{service_id}")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"baseUrl":"http://127.0.0.1:7879","apiKey":"********"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(moved_without_key.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(moved_without_key).await;
    assert!(errors.as_array().unwrap().iter().any(|error| {
        error["propertyName"] == "apiKey"
            && error["errorMessage"] == "Enter the API key again when changing the base URL"
    }));

    let moved_with_key = app
        .clone()
        .oneshot(
            authed(Request::put(format!("/api/v1/service/{service_id}")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"baseUrl":"http://127.0.0.1:7879","apiKey":"new-secret"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(moved_with_key.status(), StatusCode::ACCEPTED);
    let bytes = moved_with_key
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes();
    assert!(!String::from_utf8_lossy(&bytes).contains("new-secret"));
    let moved: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(moved["version"], 3);
    assert_eq!(moved["baseUrl"], "http://127.0.0.1:7879");
    assert_eq!(moved["apiKey"], "********");

    let list = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/service")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list.status(), StatusCode::OK);
    assert_eq!(response_json(list).await.as_array().unwrap().len(), 1);

    let stale_delete = app
        .clone()
        .oneshot(
            authed(Request::delete(format!(
                "/api/v1/service/{service_id}?version=2"
            )))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale_delete.status(), StatusCode::CONFLICT);

    let invalid_delete_version = app
        .clone()
        .oneshot(
            authed(Request::delete(format!(
                "/api/v1/service/{service_id}?version=0"
            )))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_delete_version.status(), StatusCode::BAD_REQUEST);

    let delete = app
        .clone()
        .oneshot(
            authed(Request::delete(format!(
                "/api/v1/service/{service_id}?version=3"
            )))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(delete.status(), StatusCode::OK);

    let missing = app
        .oneshot(
            authed(Request::builder())
                .uri(format!("/api/v1/service/{service_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn service_validation_returns_failure_array() {
    let app = test_app().await;
    let response = app
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"name":" ","kind":"unknown","baseUrl":"http://user:pass@example.test?x=1","apiKey":" ","priority":20000}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(response).await;
    let errors = errors.as_array().unwrap();
    for property in ["name", "kind", "baseUrl", "apiKey", "priority"] {
        assert!(
            errors.iter().any(|error| {
                error["propertyName"] == property
                    && error["errorMessage"].is_string()
                    && error["severity"] == "error"
            }),
            "missing validation error for {property}"
        );
    }
}

#[tokio::test]
async fn status_aggregates_healthy_and_unhealthy_services() {
    let mock_url = start_mock(
        Router::new()
            .route("/api/v3/system/status", get(mock_status))
            .with_state("secret"),
    )
    .await;
    let app = test_app().await;

    let good_create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(good_create.status(), StatusCode::CREATED);
    let good_id = response_json(good_create).await["id"].as_i64().unwrap();

    let bad_create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr Bad Key","kind":"radarr","baseUrl":"{mock_url}","apiKey":"wrong"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_create.status(), StatusCode::CREATED);
    let bad_id = response_json(bad_create).await["id"].as_i64().unwrap();

    let status_response = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status_response.status(), StatusCode::OK);
    let statuses = response_json(status_response).await;
    let statuses = statuses.as_array().unwrap();
    assert_eq!(statuses.len(), 2);
    let good = statuses
        .iter()
        .find(|entry| entry["serviceId"] == good_id)
        .unwrap();
    assert_eq!(good["healthy"], true);
    assert_eq!(good["appName"], "Radarr");
    assert_eq!(good["version"], "0.1.0");
    assert_eq!(good["migrationVersion"], 3);
    assert!(good.get("error").is_none());
    let bad = statuses
        .iter()
        .find(|entry| entry["serviceId"] == bad_id)
        .unwrap();
    assert_eq!(bad["healthy"], false);
    assert_eq!(bad["error"], "service returned HTTP 401");
    assert!(bad.get("appName").is_none());

    let test_ok = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service/test"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Test","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(test_ok.status(), StatusCode::OK);
    let tested = response_json(test_ok).await;
    assert_eq!(tested["valid"], true);
    assert_eq!(tested["tested"], true);
    assert_eq!(tested["appName"], "Radarr");
    assert_eq!(tested["migrationVersion"], 3);

    let test_stored_key = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service/test"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"id":{good_id},"version":1,"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"********"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(test_stored_key.status(), StatusCode::OK);
    assert_eq!(response_json(test_stored_key).await["appName"], "Radarr");

    let test_stored_key_kind = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service/test"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"id":{good_id},"version":1,"name":"Radarr","kind":"prowlarr","baseUrl":"{mock_url}","apiKey":"********"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(test_stored_key_kind.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(test_stored_key_kind).await;
    assert!(errors.as_array().unwrap().iter().any(|error| {
        error["propertyName"] == "apiKey"
            && error["errorMessage"] == "Enter the API key to test a different service kind"
    }));

    let test_stale_version = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service/test"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"id":{good_id},"version":99,"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"********"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(test_stale_version.status(), StatusCode::CONFLICT);

    let disabled_create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr Disabled","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret","enable":false}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(disabled_create.status(), StatusCode::CREATED);
    let disabled_id = response_json(disabled_create).await["id"].as_i64().unwrap();

    let test_disabled_stored = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service/test"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"id":{disabled_id},"name":"Radarr Disabled","kind":"radarr","baseUrl":"{mock_url}","apiKey":"********"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(test_disabled_stored.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(test_disabled_stored).await;
    assert!(errors.as_array().unwrap().iter().any(|error| {
        error["propertyName"] == "apiKey"
            && error["errorMessage"] == "Enter the API key to test a disabled service"
    }));

    let test_disabled_explicit = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service/test"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"id":{disabled_id},"name":"Radarr Disabled","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(test_disabled_explicit.status(), StatusCode::OK);

    let test_stored_key_moved = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service/test"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"id":{good_id},"name":"Radarr","kind":"radarr","baseUrl":"http://127.0.0.1:1","apiKey":"********"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(test_stored_key_moved.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(test_stored_key_moved).await;
    assert!(errors.as_array().unwrap().iter().any(|error| {
        error["propertyName"] == "apiKey"
            && error["errorMessage"] == "Enter the API key again when changing the base URL"
    }));

    let test_bad_key = app
        .oneshot(
            authed(Request::post("/api/v1/service/test"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Test","kind":"radarr","baseUrl":"{mock_url}","apiKey":"wrong"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(test_bad_key.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(test_bad_key).await;
    assert!(errors.as_array().unwrap().iter().any(|error| {
        error["propertyName"] == "baseUrl"
            && error["errorMessage"] == "Could not connect to service: service returned HTTP 401"
    }));
}

#[tokio::test]
async fn search_aggregates_prowlarr_results_and_reports_all_failures() {
    let mock_url = start_mock(
        Router::new()
            .route("/api/v1/search", get(mock_search))
            .with_state("secret"),
    )
    .await;
    let app = test_app().await;

    let good_create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Prowlarr","kind":"prowlarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(good_create.status(), StatusCode::CREATED);
    let good = response_json(good_create).await;
    let good_id = good["id"].as_i64().unwrap();

    let bad_create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Prowlarr Bad","kind":"prowlarr","baseUrl":"{mock_url}","apiKey":"wrong"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_create.status(), StatusCode::CREATED);
    let bad_id = response_json(bad_create).await["id"].as_i64().unwrap();

    let search = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/search?query=Matrix&limit=10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(search.status(), StatusCode::OK);
    let results = response_json(search).await;
    let results = results.as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["serviceId"], good_id);
    assert_eq!(results[0]["serviceName"], "Prowlarr");
    assert_eq!(results[0]["release"]["title"], "Matrix");
    assert_eq!(results[0]["release"]["guid"], "g1");

    let missing_query = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/search?limit=10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_query.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(missing_query).await;
    assert!(errors.as_array().unwrap().iter().any(|error| {
        error["propertyName"] == "query" && error["errorMessage"] == "Search query is required"
    }));

    let invalid_limit = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/search?query=Matrix&limit=0")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_limit.status(), StatusCode::BAD_REQUEST);

    let disable_good = app
        .clone()
        .oneshot(
            authed(Request::put(format!("/api/v1/service/{good_id}")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"enable":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(disable_good.status(), StatusCode::ACCEPTED);

    let failed_search = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/search?query=Matrix&limit=10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(failed_search.status(), StatusCode::BAD_GATEWAY);
    let body = response_json(failed_search).await;
    let message = body["message"].as_str().unwrap();
    assert!(message.contains("search failed"));
    assert!(!message.contains("secret"));
    assert!(!message.contains("wrong"));

    let disable_bad = app
        .clone()
        .oneshot(
            authed(Request::put(format!("/api/v1/service/{bad_id}")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"enable":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(disable_bad.status(), StatusCode::ACCEPTED);

    let empty_search = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/search?query=Matrix")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(empty_search.status(), StatusCode::OK);
    assert!(
        response_json(empty_search)
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn sync_triggers_prowlarr_applications_and_reports_per_service_results() {
    let calls = std::sync::Arc::new(tokio::sync::Mutex::new(Vec::new()));
    let mock_url = start_mock(
        Router::new()
            .route("/api/v1/applications/sync", post(mock_sync))
            .with_state(MockSyncState {
                expected_key: "secret",
                calls: calls.clone(),
            }),
    )
    .await;
    let app = test_app().await;

    let good_create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Prowlarr","kind":"prowlarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(good_create.status(), StatusCode::CREATED);
    let good_id = response_json(good_create).await["id"].as_i64().unwrap();

    let bad_create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Prowlarr Bad","kind":"prowlarr","baseUrl":"{mock_url}","apiKey":"wrong"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_create.status(), StatusCode::CREATED);
    let bad_id = response_json(bad_create).await["id"].as_i64().unwrap();

    let disabled_create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Prowlarr Disabled","kind":"prowlarr","baseUrl":"{mock_url}","apiKey":"disabled","enable":false}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(disabled_create.status(), StatusCode::CREATED);

    let sonarr_create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Sonarr","kind":"sonarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sonarr_create.status(), StatusCode::CREATED);

    let unauthorized = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sync")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

    let sync = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/sync"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"forceSync":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sync.status(), StatusCode::OK);
    let results = response_json(sync).await;
    let results = results.as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["serviceId"], good_id);
    assert_eq!(results[0]["serviceName"], "Prowlarr");
    assert_eq!(results[0]["result"]["added"], 1);
    assert_eq!(
        results[0]["result"]["applications"][0]["implementation"],
        "Sonarr"
    );
    assert!(results[0].get("error").is_none());
    assert_eq!(results[1]["serviceId"], bad_id);
    assert_eq!(results[1]["serviceName"], "Prowlarr Bad");
    assert!(results[1].get("result").is_none());
    let error = results[1]["error"].as_str().unwrap();
    assert_eq!(error, "service returned HTTP 401");
    assert!(!error.contains("secret"));
    assert!(!error.contains("wrong"));

    {
        let recorded = calls.lock().await;
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0]["forceSync"], true);
    }

    let default_sync = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/sync"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(default_sync.status(), StatusCode::OK);
    let default_results = response_json(default_sync).await;
    assert_eq!(default_results.as_array().unwrap().len(), 2);
    let recorded = calls.lock().await;
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[1]["forceSync"], false);
}

#[tokio::test]
async fn cookie_mutations_reject_cross_origin_requests_but_api_keys_are_exempt() {
    let app = test_app().await;
    let setup = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/setup")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"username":"admin","password":"correct horse"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(setup.status(), StatusCode::CREATED);
    let cookie = setup
        .headers()
        .get(header::SET_COOKIE)
        .expect("session cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let cross_origin_sync = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sync")
                .header(header::COOKIE, &cookie)
                .header(header::HOST, "localhost")
                .header(header::ORIGIN, "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_origin_sync.status(), StatusCode::FORBIDDEN);

    let same_origin_sync = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sync")
                .header(header::COOKIE, &cookie)
                .header(header::HOST, "localhost")
                .header(header::ORIGIN, "http://localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(same_origin_sync.status(), StatusCode::OK);

    let missing_origin_sync = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sync")
                .header(header::COOKIE, &cookie)
                .header(header::HOST, "localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_origin_sync.status(), StatusCode::OK);

    let cross_origin_get = app
        .clone()
        .oneshot(
            Request::get("/api/v1/system/status")
                .header(header::COOKIE, &cookie)
                .header(header::HOST, "localhost")
                .header(header::ORIGIN, "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_origin_get.status(), StatusCode::OK);

    let api_key_cross_origin = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/sync"))
                .header(header::HOST, "localhost")
                .header(header::ORIGIN, "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(api_key_cross_origin.status(), StatusCode::OK);
}

#[tokio::test]
async fn library_aggregates_normalized_items_and_filters_by_kind_and_query() {
    let mock_url = start_mock(
        Router::new()
            .route("/api/v3/movie", get(mock_movies))
            .route("/api/v3/series", get(mock_series))
            .route("/api/v1/artist", get(mock_artists))
            .route("/api/v1/author", get(mock_authors))
            .with_state("secret"),
    )
    .await;
    let app = test_app().await;

    for (name, kind, api_key) in [
        ("Radarr", "radarr", "secret"),
        ("Radarr Bad", "radarr", "wrong"),
        ("Sonarr", "sonarr", "secret"),
        ("Lidarr", "lidarr", "secret"),
        ("Readarr", "readarr", "secret"),
    ] {
        let response = app
            .clone()
            .oneshot(
                authed(Request::post("/api/v1/service"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"name":"{name}","kind":"{kind}","baseUrl":"{mock_url}","apiKey":"{api_key}"}}"#
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED, "{name}");
    }

    let response = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/library")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = response_json(response).await;
    assert!(response.get("groupsTruncated").is_none());
    let groups = response["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 5);

    let radarr = groups
        .iter()
        .find(|group| group["serviceName"] == "Radarr")
        .unwrap();
    assert_eq!(radarr["kind"], "radarr");
    assert_eq!(radarr["items"].as_array().unwrap().len(), 2);
    assert_eq!(radarr["items"][0]["remoteId"], 1);
    assert_eq!(radarr["items"][0]["title"], "The Matrix");
    assert_eq!(radarr["items"][0]["year"], 1999);
    assert_eq!(radarr["items"][0]["monitored"], true);
    assert_eq!(radarr["items"][0]["path"], "/movies/The Matrix");
    assert!(radarr["items"][0].get("resource").is_none());
    assert!(radarr.get("error").is_none());
    assert!(radarr.get("truncated").is_none());

    let bad = groups
        .iter()
        .find(|group| group["serviceName"] == "Radarr Bad")
        .unwrap();
    assert_eq!(bad["items"].as_array().unwrap().len(), 0);
    assert_eq!(bad["error"], "service returned HTTP 401");

    let sonarr = groups
        .iter()
        .find(|group| group["serviceName"] == "Sonarr")
        .unwrap();
    assert_eq!(sonarr["items"][0]["title"], "Severance");
    let lidarr = groups
        .iter()
        .find(|group| group["serviceName"] == "Lidarr")
        .unwrap();
    assert_eq!(lidarr["items"][0]["title"], "The Beatles");
    let readarr = groups
        .iter()
        .find(|group| group["serviceName"] == "Readarr")
        .unwrap();
    assert_eq!(readarr["items"][0]["title"], "Frank Herbert");

    let filtered = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/library?kind=radarr&query=MATRIX")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(filtered.status(), StatusCode::OK);
    let filtered = response_json(filtered).await;
    let filtered = filtered["groups"].as_array().unwrap();
    assert_eq!(filtered.len(), 2);
    let good = filtered
        .iter()
        .find(|group| group["serviceName"] == "Radarr")
        .unwrap();
    assert_eq!(good["items"].as_array().unwrap().len(), 1);
    assert_eq!(good["items"][0]["title"], "The Matrix");

    let invalid_kind = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri("/api/v1/library?kind=prowlarr")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_kind.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(invalid_kind).await;
    assert!(
        errors
            .as_array()
            .unwrap()
            .iter()
            .any(|error| { error["propertyName"] == "kind" && error["errorMessage"].is_string() })
    );

    let long_query = format!("/api/v1/library?query={}", "a".repeat(201));
    let too_long = app
        .oneshot(
            authed(Request::builder())
                .uri(long_query)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(too_long.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(too_long).await;
    assert!(
        errors
            .as_array()
            .unwrap()
            .iter()
            .any(|error| { error["propertyName"] == "query" && error["errorMessage"].is_string() })
    );
}

#[tokio::test]
async fn library_item_detail_and_monitored_update_use_service_version() {
    let state = MockLibraryItemState {
        etag: Some("\"movie-v1\""),
        ..mock_library_item_state("secret")
    };
    let last_put = state.last_put.clone();
    let mock_url = start_mock(
        Router::new()
            .route(
                "/api/v3/movie/{id}",
                get(mock_movie_item).put(mock_movie_item_update),
            )
            .with_state(state),
    )
    .await;
    let app = test_app().await;

    let create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);
    let created = response_json(create).await;
    let service_id = created["id"].as_i64().unwrap();
    let service_version = created["version"].as_i64().unwrap();

    let detail = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri(format!("/api/v1/library/{service_id}/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(detail.status(), StatusCode::OK);
    let detail = response_json(detail).await;
    assert_eq!(detail["serviceId"], service_id);
    assert_eq!(detail["serviceVersion"], service_version);
    assert_eq!(detail["serviceName"], "Radarr");
    assert_eq!(detail["kind"], "radarr");
    assert_eq!(detail["remoteId"], 1);
    assert_eq!(detail["title"], "The Matrix");
    assert_eq!(detail["year"], 1999);
    assert_eq!(detail["monitored"], true);
    assert_eq!(detail["path"], "/movies/The Matrix");
    assert_eq!(detail["overview"], "A hacker learns the truth.");
    assert_eq!(detail["status"], "released");

    let missing = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri(format!("/api/v1/library/{service_id}/2"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    let invalid_remote = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri(format!("/api/v1/library/{service_id}/0"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_remote.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(invalid_remote).await;
    assert!(errors.as_array().unwrap().iter().any(|error| {
        error["propertyName"] == "remoteId" && error["errorMessage"] == "Remote id must be positive"
    }));

    let unsupported = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Prowlarr","kind":"prowlarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unsupported.status(), StatusCode::CREATED);
    let unsupported = response_json(unsupported).await;
    let unsupported_id = unsupported["id"].as_i64().unwrap();
    let unsupported_detail = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri(format!("/api/v1/library/{unsupported_id}/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unsupported_detail.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(unsupported_detail).await;
    assert!(errors.as_array().unwrap().iter().any(|error| {
        error["propertyName"] == "serviceId"
            && error["errorMessage"] == "Service kind does not support library items"
    }));

    let invalid_update = app
        .clone()
        .oneshot(
            authed(Request::put(format!("/api/v1/library/{service_id}/1")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_update.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(invalid_update).await;
    let properties: Vec<&str> = errors
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|error| error["propertyName"].as_str())
        .collect();
    assert!(properties.contains(&"version"));
    assert!(properties.contains(&"monitored"));

    let stale = app
        .clone()
        .oneshot(
            authed(Request::put(format!("/api/v1/library/{service_id}/1")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"version":{},"monitored":false}}"#,
                    service_version + 1
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert!(last_put.lock().await.is_none());

    let update = app
        .clone()
        .oneshot(
            authed(Request::put(format!("/api/v1/library/{service_id}/1")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"version":{service_version},"monitored":false}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(update.status(), StatusCode::ACCEPTED);
    assert_eq!(
        update
            .headers()
            .get(header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap(),
        format!("/api/v1/library/{service_id}/1")
    );
    let updated = response_json(update).await;
    assert_eq!(updated["monitored"], false);
    assert_eq!(updated["serviceVersion"], service_version);
    assert_eq!(updated["title"], "The Matrix");
    assert_eq!(updated["overview"], "A hacker learns the truth.");
    let put = last_put.lock().await.clone().expect("PUT body");
    assert_eq!(put["monitored"], false);
    assert_eq!(put["title"], "The Matrix");
    assert_eq!(put["tmdbId"], 603);
    assert_eq!(put["minimumAvailability"], "released");
}

#[tokio::test]
async fn library_item_update_binds_browser_sessions() {
    let state = mock_library_item_state("secret");
    let mock_url = start_mock(
        Router::new()
            .route(
                "/api/v3/movie/{id}",
                get(mock_movie_item).put(mock_movie_item_update),
            )
            .with_state(state),
    )
    .await;
    let app = test_app().await;

    let setup = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/setup")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"username":"admin","password":"correct horse"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(setup.status(), StatusCode::CREATED);
    let cookie = setup
        .headers()
        .get(header::SET_COOKIE)
        .expect("session cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let _ = response_json(setup).await;

    let status = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/status")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let session_id = response_json(status).await["sessionId"].as_i64().unwrap();

    let create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);
    let created = response_json(create).await;
    let service_id = created["id"].as_i64().unwrap();
    let service_version = created["version"].as_i64().unwrap();

    let missing = app
        .clone()
        .oneshot(
            Request::put(format!("/api/v1/library/{service_id}/1"))
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"version":{service_version},"monitored":false}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(missing).await;
    assert!(errors.as_array().unwrap().iter().any(|error| {
        error["propertyName"] == "sessionId"
            && error["errorMessage"] == "Session id is required; reload the library item"
    }));

    let wrong = app
        .clone()
        .oneshot(
            Request::put(format!("/api/v1/library/{service_id}/1"))
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"version":{service_version},"monitored":false,"sessionId":{}}}"#,
                    session_id + 1
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::CONFLICT);

    let correct = app
        .oneshot(
            Request::put(format!("/api/v1/library/{service_id}/1"))
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"version":{service_version},"monitored":false,"sessionId":{session_id}}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(correct.status(), StatusCode::ACCEPTED);
    assert_eq!(response_json(correct).await["monitored"], false);
}

#[tokio::test]
async fn library_item_update_rejects_service_change_during_remote_fetch() {
    let entered = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let release = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let state = MockLibraryItemState {
        get_entered: Some(entered.clone()),
        get_release: Some(release.clone()),
        ..mock_library_item_state("secret")
    };
    let last_put = state.last_put.clone();
    let mock_url = start_mock(
        Router::new()
            .route(
                "/api/v3/movie/{id}",
                get(mock_movie_item).put(mock_movie_item_update),
            )
            .with_state(state),
    )
    .await;
    let app = test_app().await;

    let create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);
    let created = response_json(create).await;
    let service_id = created["id"].as_i64().unwrap();
    let service_version = created["version"].as_i64().unwrap();

    let update_task = tokio::spawn({
        let app = app.clone();
        async move {
            app.oneshot(
                authed(Request::put(format!("/api/v1/library/{service_id}/1")))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"version":{service_version},"monitored":false}}"#
                    )))
                    .unwrap(),
            )
            .await
            .unwrap()
        }
    });
    entered.wait().await;

    let change = app
        .clone()
        .oneshot(
            authed(Request::put(format!("/api/v1/service/{service_id}")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"version":1,"enable":false}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(change.status(), StatusCode::ACCEPTED);
    assert_eq!(response_json(change).await["version"], 2);

    release.wait().await;
    let response = update_task.await.unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(last_put.lock().await.is_none());
}

#[tokio::test]
async fn library_item_update_rejects_unconfirmed_upstream_state() {
    let state = MockLibraryItemState {
        etag: Some("\"movie-v1\""),
        ignore_monitored: true,
        ..mock_library_item_state("secret")
    };
    let last_put = state.last_put.clone();
    let mock_url = start_mock(
        Router::new()
            .route(
                "/api/v3/movie/{id}",
                get(mock_movie_item).put(mock_movie_item_update),
            )
            .with_state(state),
    )
    .await;
    let app = test_app().await;

    let create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);
    let created = response_json(create).await;
    let service_id = created["id"].as_i64().unwrap();
    let service_version = created["version"].as_i64().unwrap();

    let response = app
        .oneshot(
            authed(Request::put(format!("/api/v1/library/{service_id}/1")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"version":{service_version},"monitored":false}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    let body = response_json(response).await;
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("did not confirm the requested monitored state")
    );
    assert!(last_put.lock().await.is_some());
}

#[tokio::test]
async fn library_item_responses_hold_admission_until_body_delivery() {
    let state = mock_library_item_state("secret");
    let mock_url = start_mock(
        Router::new()
            .route(
                "/api/v3/movie/{id}",
                get(mock_movie_item).put(mock_movie_item_update),
            )
            .with_state(state),
    )
    .await;
    let app = test_app().await;

    let create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);
    let service_id = response_json(create).await["id"].as_i64().unwrap();

    let first = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri(format!("/api/v1/library/{service_id}/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let second = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri(format!("/api/v1/library/{service_id}/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::OK);
    let overloaded = app
        .clone()
        .oneshot(
            authed(Request::builder())
                .uri(format!("/api/v1/library/{service_id}/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(overloaded.status(), StatusCode::TOO_MANY_REQUESTS);
    drop(first);
    drop(second);
    let after = app
        .oneshot(
            authed(Request::builder())
                .uri(format!("/api/v1/library/{service_id}/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after.status(), StatusCode::OK);
}

#[tokio::test]
async fn ui_assets_are_served_with_security_headers() {
    let app = test_app().await;
    let page = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    assert!(
        page.headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    assert!(
        page.headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("default-src 'self'")
    );
    assert_eq!(
        page.headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .unwrap()
            .to_str()
            .unwrap(),
        "nosniff"
    );
    let html = page.into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&html).contains("MediaStack"));

    let script = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/assets/app.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(script.status(), StatusCode::OK);
    assert!(
        script
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/javascript")
    );
    let script = script.into_body().collect().await.unwrap().to_bytes();
    let script = String::from_utf8_lossy(&script);
    assert!(script.contains("/api/v1/status"));
    assert!(script.contains("/api/v1/library/"));
    assert!(script.contains("libraryItemMutations"));

    let styles = app
        .oneshot(
            Request::builder()
                .uri("/assets/styles.css")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(styles.status(), StatusCode::OK);
    assert!(
        styles
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/css")
    );
}

#[tokio::test]
async fn auth_setup_login_and_protected_routes() {
    let app = test_app().await;

    let status_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status_response.status(), StatusCode::OK);
    let status = response_json(status_response).await;
    assert_eq!(status["setupRequired"], true);
    assert_eq!(status["authRevision"], 0);
    assert!(status["sessionId"].is_null());

    let unauthorized = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/service")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

    let setup_response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/setup")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"username":"admin","password":"correct horse"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(setup_response.status(), StatusCode::CREATED);
    let cookie = setup_response
        .headers()
        .get(header::SET_COOKIE)
        .expect("session cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert_eq!(response_json(setup_response).await["username"], "admin");

    let me_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/me")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(me_response.status(), StatusCode::OK);
    assert_eq!(response_json(me_response).await["username"], "admin");

    let service_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/service")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(service_response.status(), StatusCode::OK);

    let repeat_setup = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/setup")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"username":"other","password":"correct horse"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(repeat_setup.status(), StatusCode::CONFLICT);

    let wrong_login = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"username":"admin","password":"wrong"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong_login.status(), StatusCode::UNAUTHORIZED);

    let login_response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"username":"admin","password":"correct horse"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login_response.status(), StatusCode::OK);
    let login_cookie = login_response
        .headers()
        .get(header::SET_COOKIE)
        .expect("login session cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let invalid_logout = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/logout")
                .header(header::COOKIE, "mediastack_session_r0=not-a-real-session")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_logout.status(), StatusCode::NO_CONTENT);
    let status_after_invalid_logout = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/status")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status_after_invalid_logout = response_json(status_after_invalid_logout).await;
    assert_eq!(status_after_invalid_logout["authenticated"], true);
    assert_eq!(status_after_invalid_logout["authRevision"], 0);
    assert!(status_after_invalid_logout["sessionId"].as_i64().unwrap() > 0);

    let logout_response = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/logout")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout_response.status(), StatusCode::NO_CONTENT);
    let cleared = logout_response
        .headers()
        .get(header::SET_COOKIE)
        .expect("clear old revision cookie")
        .to_str()
        .unwrap();
    assert!(cleared.starts_with("mediastack_session_r0=;"));
    assert!(cleared.contains("Max-Age=0"));

    let after_logout = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/me")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);
    let after_logout_other_session = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/me")
                .header(header::COOKIE, &login_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        after_logout_other_session.status(),
        StatusCode::UNAUTHORIZED
    );

    let status_after_logout = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response_json(status_after_logout).await["authRevision"], 1);

    let stale_login = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"username":"admin","password":"correct horse","authRevision":0}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale_login.status(), StatusCode::CONFLICT);

    let fresh_login = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"username":"admin","password":"correct horse","authRevision":1}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fresh_login.status(), StatusCode::OK);
    let fresh_cookie = fresh_login
        .headers()
        .get(header::SET_COOKIE)
        .expect("fresh session cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert!(fresh_cookie.starts_with("mediastack_session_r1="));

    let fresh_me = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/me")
                .header(header::COOKIE, &fresh_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fresh_me.status(), StatusCode::OK);

    let both_cookies = format!("{login_cookie}; {fresh_cookie}");
    let successor_me = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/me")
                .header(header::COOKIE, both_cookies)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(successor_me.status(), StatusCode::OK);

    let cross_origin_logout = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/logout")
                .header(header::COOKIE, &fresh_cookie)
                .header(header::HOST, "localhost")
                .header(header::ORIGIN, "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_origin_logout.status(), StatusCode::FORBIDDEN);

    let same_origin_logout = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/logout")
                .header(header::COOKIE, &fresh_cookie)
                .header(header::HOST, "localhost")
                .header(header::ORIGIN, "http://localhost")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(same_origin_logout.status(), StatusCode::NO_CONTENT);
    let fresh_after_logout = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/me")
                .header(header::COOKIE, &fresh_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fresh_after_logout.status(), StatusCode::UNAUTHORIZED);

    let api_key_response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/service")
                .header("x-api-key", API_KEY)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(api_key_response.status(), StatusCode::OK);
}

#[tokio::test]
async fn library_item_update_maps_precondition_failure_to_conflict() {
    let state = MockLibraryItemState {
        precondition_failed: true,
        ..mock_library_item_state("secret")
    };
    let last_put = state.last_put.clone();
    let mock_url = start_mock(
        Router::new()
            .route(
                "/api/v3/movie/{id}",
                get(mock_movie_item).put(mock_movie_item_update),
            )
            .with_state(state),
    )
    .await;
    let app = test_app().await;

    let create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);
    let created = response_json(create).await;
    let service_id = created["id"].as_i64().unwrap();
    let service_version = created["version"].as_i64().unwrap();

    let response = app
        .oneshot(
            authed(Request::put(format!("/api/v1/library/{service_id}/1")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"version":{service_version},"monitored":false}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = response_json(response).await;
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("library item was changed on the service")
    );
    assert!(last_put.lock().await.is_none());
}

#[tokio::test]
async fn library_item_update_ignores_weak_etags() {
    let state = MockLibraryItemState {
        etag: Some("W/\"movie-v1\""),
        ..mock_library_item_state("secret")
    };
    let last_put = state.last_put.clone();
    let mock_url = start_mock(
        Router::new()
            .route(
                "/api/v3/movie/{id}",
                get(mock_movie_item).put(mock_movie_item_update),
            )
            .with_state(state),
    )
    .await;
    let app = test_app().await;

    let create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);
    let created = response_json(create).await;
    let service_id = created["id"].as_i64().unwrap();
    let service_version = created["version"].as_i64().unwrap();

    let response = app
        .oneshot(
            authed(Request::put(format!("/api/v1/library/{service_id}/1")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"version":{service_version},"monitored":false}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(response_json(response).await["monitored"], false);
    assert!(last_put.lock().await.is_some());
}

#[tokio::test]
async fn library_item_update_holds_service_gate_during_put() {
    let put_entered = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let put_release = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let state = MockLibraryItemState {
        put_entered: Some(put_entered.clone()),
        put_release: Some(put_release.clone()),
        ..mock_library_item_state("secret")
    };
    let mock_url = start_mock(
        Router::new()
            .route(
                "/api/v3/movie/{id}",
                get(mock_movie_item).put(mock_movie_item_update),
            )
            .with_state(state),
    )
    .await;
    let app = test_app().await;

    let create = app
        .clone()
        .oneshot(
            authed(Request::post("/api/v1/service"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(format!(
                    r#"{{"name":"Radarr","kind":"radarr","baseUrl":"{mock_url}","apiKey":"secret"}}"#
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);
    let created = response_json(create).await;
    let service_id = created["id"].as_i64().unwrap();
    let service_version = created["version"].as_i64().unwrap();

    let update_task = tokio::spawn({
        let app = app.clone();
        async move {
            app.oneshot(
                authed(Request::put(format!("/api/v1/library/{service_id}/1")))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"version":{service_version},"monitored":false}}"#
                    )))
                    .unwrap(),
            )
            .await
            .unwrap()
        }
    });
    put_entered.wait().await;

    let mut service_update = tokio::spawn({
        let app = app.clone();
        async move {
            app.oneshot(
                authed(Request::put(format!("/api/v1/service/{service_id}")))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(format!(
                        r#"{{"version":{service_version},"enable":false}}"#
                    )))
                    .unwrap(),
            )
            .await
            .unwrap()
        }
    });
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(150), &mut service_update)
            .await
            .is_err()
    );
    put_release.wait().await;

    let update_response = update_task.await.unwrap();
    assert_eq!(update_response.status(), StatusCode::ACCEPTED);
    assert_eq!(response_json(update_response).await["monitored"], false);
    let service_response = service_update.await.unwrap();
    assert_eq!(service_response.status(), StatusCode::ACCEPTED);
    let updated = response_json(service_response).await;
    assert_eq!(updated["version"], service_version + 1);
    assert_eq!(updated["enable"], false);
}
