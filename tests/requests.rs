use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use mediastack_rs::bootstrap;
use mediastack_rs::build_app;
use mediastack_rs::db;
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

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("response body")
        .to_bytes();

    serde_json::from_slice(&bytes).expect("json response")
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
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["title"], "The Matrix");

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
                    .uri("/api/v1/request/1?version=1"),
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
                    .uri("/api/v1/request/1?version=0"),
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
                    .uri("/api/v1/request/1?version=2"),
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
        .oneshot(
            authed(Request::builder().uri("/api/v1/request/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_service_delete.status(), StatusCode::OK);
    assert!(response_json(after_service_delete).await["serviceId"].is_null());
}

#[tokio::test]
async fn request_update_preserves_omitted_status() {
    let app = test_app().await;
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
                json!({"kind": "sonarr", "title": "Severance", "status": "requested"}).to_string(),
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
                json!({"version": 1, "kind": "sonarr", "title": "Severance", "note": "Updated"})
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
