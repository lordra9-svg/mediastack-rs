use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use mediastack_rs::bootstrap;
use mediastack_rs::build_app;
use mediastack_rs::db;
use mediastack_rs::repositories::sqlite::{SqliteRequestRepository, SqliteServiceRepository};
use mediastack_rs::repositories::{
    RepositoryError, RequestFields, RequestRepository, ServiceFields, ServiceRepository,
};
use serde_json::{Value, json};
use tower::ServiceExt;

const API_KEY: &str = "test-api-key";

fn authed(builder: axum::http::request::Builder) -> axum::http::request::Builder {
    builder.header("x-api-key", API_KEY)
}

async fn test_app() -> axum::Router {
    let pool = db::connect_memory().await.expect("in-memory database");

    build_app(bootstrap::sqlite_state(pool, Some(API_KEY.to_string()), false).await)
}

fn session_cookie(response: &axum::response::Response) -> String {
    response
        .headers()
        .get(header::SET_COOKIE)
        .expect("session cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

async fn setup_cookie(app: &axum::Router) -> String {
    let response = app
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
    assert_eq!(response.status(), StatusCode::CREATED);
    session_cookie(&response)
}

async fn login_cookie(app: &axum::Router) -> String {
    let response = app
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
    assert_eq!(response.status(), StatusCode::OK);
    session_cookie(&response)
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

async fn request_history(app: &axum::Router) -> String {
    let response = app
        .clone()
        .oneshot(
            authed(Request::builder().uri("/api/v1/request"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    body["historyId"]
        .as_str()
        .expect("request history id")
        .to_string()
}

async fn create_service(app: &axum::Router, name: &str, kind: &str) -> i64 {
    let response = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/service")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "name": name,
                    "kind": kind,
                    "baseUrl": "http://127.0.0.1:7878",
                    "apiKey": "secret"
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    response_json(response).await["id"].as_i64().unwrap()
}

#[tokio::test]
async fn requests_require_auth() {
    let app = test_app().await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/request")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn requests_create_list_update_and_delete() {
    let app = test_app().await;
    let service_id = create_service(&app, "Radarr", "radarr").await;
    let history = request_history(&app).await;

    let create = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/request")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "kind": "Radarr",
                    "title": "  The Matrix  ",
                    "year": 1999,
                    "serviceId": service_id,
                    "remoteId": 603,
                    "note": "  Watch this  "
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create.status(), StatusCode::CREATED);
    assert_eq!(
        create.headers().get(header::LOCATION).unwrap(),
        "/api/v1/request/1"
    );
    let created = response_json(create).await;
    assert_eq!(created["id"], 1);
    assert_eq!(created["version"], 1);
    assert_eq!(created["kind"], "radarr");
    assert_eq!(created["title"], "The Matrix");
    assert_eq!(created["year"], 1999);
    assert_eq!(created["serviceId"], service_id);
    assert_eq!(created["remoteId"], 603);
    assert_eq!(created["status"], "wanted");
    assert_eq!(created["note"], "Watch this");

    let list = app
        .clone()
        .oneshot(
            authed(Request::builder().uri("/api/v1/request"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list.status(), StatusCode::OK);
    let listed = response_json(list).await;
    assert_eq!(listed["historyId"], history);
    assert!(listed["sessionId"].is_null());
    let requests = listed["requests"].as_array().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["title"], "The Matrix");

    let update = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/request/1")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "version": 1,
                    "kind": "radarr",
                    "title": "The Matrix",
                    "year": 1999,
                    "serviceId": service_id,
                    "remoteId": 603,
                    "status": "available",
                    "note": "  "
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(update.status(), StatusCode::ACCEPTED);
    let updated = response_json(update).await;
    assert_eq!(updated["version"], 2);
    assert_eq!(updated["status"], "available");
    assert!(updated["note"].is_null());

    let stale = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/request/1")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "version": 1,
                    "kind": "radarr",
                    "title": "Stale write",
                    "status": "wanted"
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::CONFLICT);

    let invalid_version = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/request/1")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "version": 0,
                    "kind": "radarr",
                    "title": "Invalid version"
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_version.status(), StatusCode::BAD_REQUEST);

    let get = app
        .clone()
        .oneshot(
            authed(Request::builder().uri("/api/v1/request/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get.status(), StatusCode::OK);
    assert_eq!(response_json(get).await["status"], "available");

    let stale_delete = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/request/1?version=1&historyId={history}")),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale_delete.status(), StatusCode::CONFLICT);

    let invalid_delete_version = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/request/1?version=0&historyId={history}")),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_delete_version.status(), StatusCode::BAD_REQUEST);

    let delete = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/request/1?version=2&historyId={history}")),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(delete.status(), StatusCode::OK);

    let missing = app
        .oneshot(
            authed(Request::builder().uri("/api/v1/request/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn requests_validate_input_and_duplicates() {
    let app = test_app().await;
    let radarr_id = create_service(&app, "Radarr", "radarr").await;
    let sonarr_id = create_service(&app, "Sonarr", "sonarr").await;
    let history = request_history(&app).await;

    let invalid = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/request")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "kind": "prowlarr",
                    "title": "",
                    "year": 1700,
                    "serviceId": sonarr_id,
                    "remoteId": 0,
                    "status": "bogus",
                    "note": "x".repeat(501)
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(invalid).await;
    let properties: Vec<&str> = errors
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["propertyName"].as_str())
        .collect();
    assert!(properties.contains(&"kind"));
    assert!(properties.contains(&"title"));
    assert!(properties.contains(&"year"));
    assert!(properties.contains(&"remoteId"));
    assert!(properties.contains(&"status"));
    assert!(properties.contains(&"note"));

    let wrong_kind = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/request")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "kind": "radarr",
                    "title": "Mismatch",
                    "serviceId": sonarr_id
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong_kind.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(wrong_kind).await;
    assert_eq!(errors[0]["propertyName"], "serviceId");

    let missing_service = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/request")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "kind": "radarr",
                    "title": "Missing service",
                    "serviceId": 999
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_service.status(), StatusCode::BAD_REQUEST);

    let payload = json!({
        "historyId": history,
        "kind": "radarr",
        "title": "Arrival",
        "year": 2016,
        "serviceId": radarr_id
    })
    .to_string();
    let first = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/request")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(payload.clone()))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::CREATED);

    let duplicate = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/request")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "kind": "radarr",
                    "title": "arrival",
                    "year": 2016
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(duplicate.status(), StatusCode::CONFLICT);

    let delete_service = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/service/{radarr_id}")),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(delete_service.status(), StatusCode::OK);

    let after_service_delete = app
        .clone()
        .oneshot(
            authed(Request::builder().uri("/api/v1/request/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_service_delete.status(), StatusCode::OK);
    let detached = response_json(after_service_delete).await;
    assert!(detached["serviceId"].is_null());
    assert_eq!(detached["version"], 2);

    let stale_delete = app
        .oneshot(
            authed(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/request/1?version=1&historyId={history}")),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale_delete.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn request_update_preserves_omitted_status() {
    let app = test_app().await;
    let history = request_history(&app).await;
    let created = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/request")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "kind": "sonarr",
                    "title": "Severance",
                    "status": "requested"
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);

    let update = app
        .oneshot(
            authed(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/request/1")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "version": 1,
                    "kind": "sonarr",
                    "title": "Severance",
                    "note": "Updated"
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(update.status(), StatusCode::ACCEPTED);
    let updated = response_json(update).await;
    assert_eq!(updated["status"], "requested");
    assert_eq!(updated["note"], "Updated");
}

#[tokio::test]
async fn request_history_and_service_kind_guards() {
    let app = test_app().await;
    let other_app = test_app().await;
    let history = request_history(&app).await;
    let other_history = request_history(&other_app).await;
    assert_ne!(history, other_history);

    let service_id = create_service(&app, "Radarr", "radarr").await;
    let created = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/request")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "kind": "radarr",
                    "title": "History",
                    "serviceId": service_id
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);

    let missing_history = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/request")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({"kind": "radarr", "title": "No history"}).to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_history.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(missing_history).await;
    assert_eq!(errors[0]["propertyName"], "historyId");

    let wrong_history_create = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/request")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": "wrong-history",
                    "kind": "radarr",
                    "title": "Wrong history"
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong_history_create.status(), StatusCode::CONFLICT);

    let wrong_history_update = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/request/1")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": "wrong-history",
                    "version": 1,
                    "kind": "radarr",
                    "title": "Changed"
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong_history_update.status(), StatusCode::CONFLICT);

    let wrong_history_delete = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/request/1?version=1&historyId=wrong-history"),
            )
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong_history_delete.status(), StatusCode::CONFLICT);

    let kind_change = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/service/{service_id}"))
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(json!({"kind": "sonarr"}).to_string()))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(kind_change.status(), StatusCode::CONFLICT);

    let service = app
        .clone()
        .oneshot(
            authed(Request::builder().uri(format!("/api/v1/service/{service_id}")))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(service.status(), StatusCode::OK);
    assert_eq!(response_json(service).await["kind"], "radarr");

    let unlink = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/request/1")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "version": 1,
                    "kind": "radarr",
                    "title": "History"
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unlink.status(), StatusCode::ACCEPTED);
    let unlinked = response_json(unlink).await;
    assert_eq!(unlinked["version"], 2);
    assert!(unlinked["serviceId"].is_null());

    let kind_change = app
        .clone()
        .oneshot(
            authed(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/service/{service_id}"))
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(json!({"kind": "sonarr"}).to_string()))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(kind_change.status(), StatusCode::ACCEPTED);

    let wrong_kind_link = app
        .oneshot(
            authed(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/request/1")
                    .header(header::CONTENT_TYPE, "application/json"),
            )
            .body(Body::from(
                json!({
                    "historyId": history,
                    "version": 2,
                    "kind": "radarr",
                    "title": "History",
                    "serviceId": service_id
                })
                .to_string(),
            ))
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong_kind_link.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(wrong_kind_link).await;
    assert_eq!(errors[0]["propertyName"], "serviceId");
}

#[tokio::test]
async fn repository_enforces_service_link_guards_under_direct_writes() {
    let pool = db::connect_memory().await.expect("in-memory database");
    let services = SqliteServiceRepository::new(pool.clone());
    let requests = SqliteRequestRepository::new(pool);
    let now = "2026-01-01T00:00:00.000Z";

    let service = services
        .create(
            ServiceFields {
                name: "Radarr".to_string(),
                kind: "radarr".to_string(),
                base_url: "http://127.0.0.1:7878".to_string(),
                api_key: "secret".to_string(),
                enable: true,
                priority: 0,
            },
            now,
        )
        .await
        .expect("service");
    let created = requests
        .create(
            RequestFields {
                kind: "radarr".to_string(),
                title: "Linked".to_string(),
                year: Some(1999),
                service_id: Some(service.id),
                remote_id: Some(1),
                status: "wanted".to_string(),
                note: None,
            },
            now,
        )
        .await
        .expect("request");
    assert_eq!(created.service_id, Some(service.id));

    let kind_change = services
        .update(
            service.id,
            ServiceFields {
                name: "Radarr".to_string(),
                kind: "sonarr".to_string(),
                base_url: "http://127.0.0.1:7878".to_string(),
                api_key: "secret".to_string(),
                enable: true,
                priority: 0,
            },
            service.version,
            now,
        )
        .await;
    assert!(matches!(
        kind_change,
        Err(RepositoryError::ServiceKindInUse)
    ));

    let mismatched_kind = requests
        .create(
            RequestFields {
                kind: "sonarr".to_string(),
                title: "Mismatched kind".to_string(),
                year: None,
                service_id: Some(service.id),
                remote_id: None,
                status: "wanted".to_string(),
                note: None,
            },
            now,
        )
        .await;
    assert!(matches!(
        mismatched_kind,
        Err(RepositoryError::InvalidServiceLink)
    ));

    let missing_service = requests
        .create(
            RequestFields {
                kind: "radarr".to_string(),
                title: "Missing service".to_string(),
                year: None,
                service_id: Some(999_999),
                remote_id: None,
                status: "wanted".to_string(),
                note: None,
            },
            now,
        )
        .await;
    assert!(matches!(
        missing_service,
        Err(RepositoryError::InvalidServiceLink)
    ));

    assert!(services.delete(service.id).await.expect("delete service"));
    let detached = requests
        .get(created.id)
        .await
        .expect("get request")
        .expect("request exists");
    assert_eq!(detached.service_id, None);
    assert_eq!(detached.version, created.version + 1);
    assert_ne!(detached.updated_at, now);
}

#[tokio::test]
async fn request_browser_session_must_match_queue_session() {
    let app = test_app().await;
    let cookie = setup_cookie(&app).await;

    let queue = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/request")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(queue.status(), StatusCode::OK);
    let queue = response_json(queue).await;
    let history = queue["historyId"].as_str().unwrap().to_string();
    let session_id = queue["sessionId"].as_i64().expect("session id");
    assert!(session_id > 0);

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
    assert_eq!(status.status(), StatusCode::OK);
    assert_eq!(response_json(status).await["sessionId"], session_id);

    let missing_session = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/request")
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "historyId": history,
                        "kind": "radarr",
                        "title": "Missing session"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_session.status(), StatusCode::BAD_REQUEST);
    let errors = response_json(missing_session).await;
    assert_eq!(errors[0]["propertyName"], "sessionId");

    let created = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/request")
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "historyId": history,
                        "sessionId": session_id,
                        "kind": "radarr",
                        "title": "Session bound"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);

    let second_cookie = login_cookie(&app).await;
    let second_queue = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/request")
                .header(header::COOKIE, &second_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second_queue.status(), StatusCode::OK);
    let second_queue = response_json(second_queue).await;
    assert_eq!(second_queue["historyId"], history);
    let second_session_id = second_queue["sessionId"]
        .as_i64()
        .expect("second session id");
    assert_ne!(second_session_id, session_id);
    let second_status = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/status")
                .header(header::COOKIE, &second_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second_status.status(), StatusCode::OK);
    assert_eq!(
        response_json(second_status).await["sessionId"],
        second_session_id
    );

    let stale_session_update = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/v1/request/1")
                .header(header::COOKIE, &second_cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "historyId": history,
                        "sessionId": session_id,
                        "version": 1,
                        "kind": "radarr",
                        "title": "Session bound",
                        "status": "requested"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale_session_update.status(), StatusCode::CONFLICT);

    let stale_session_delete = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!(
                    "/api/v1/request/1?version=1&historyId={history}&sessionId={session_id}"
                ))
                .header(header::COOKIE, &second_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale_session_delete.status(), StatusCode::CONFLICT);

    let missing_delete_session = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/request/1?version=1&historyId={history}"))
                .header(header::COOKIE, &second_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_delete_session.status(), StatusCode::BAD_REQUEST);

    let updated = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/v1/request/1")
                .header(header::COOKIE, &second_cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "historyId": history,
                        "sessionId": second_session_id,
                        "version": 1,
                        "kind": "radarr",
                        "title": "Session bound",
                        "status": "requested"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(updated.status(), StatusCode::ACCEPTED);
    assert_eq!(response_json(updated).await["version"], 2);

    let logout = app
        .clone()
        .oneshot(
            Request::post("/api/v1/auth/logout")
                .header(header::COOKIE, &second_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::NO_CONTENT);

    let third_cookie = login_cookie(&app).await;
    let stale_after_relogin = app
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/v1/request/1")
                .header(header::COOKIE, &third_cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "historyId": history,
                        "sessionId": second_session_id,
                        "version": 2,
                        "kind": "radarr",
                        "title": "Session bound",
                        "status": "available"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale_after_relogin.status(), StatusCode::CONFLICT);
}
