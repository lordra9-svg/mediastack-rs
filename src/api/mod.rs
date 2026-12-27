pub mod auth;
pub mod dashboard;
pub mod dto;
pub mod requests;
pub mod service_resource;
pub mod services;
pub mod sync;
pub mod system;
pub mod ui;

use axum::Router;
use axum::routing::{get, post};

use crate::AppState;

pub fn public_router() -> Router<AppState> {
    Router::new()
        .route("/auth/status", get(auth::status))
        .route("/auth/setup", post(auth::setup))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
}

pub fn protected_router() -> Router<AppState> {
    Router::new()
        .route("/auth/me", get(auth::me))
        .route("/system/status", get(system::status))
        .route("/service", get(services::list).post(services::create))
        .route("/service/test", post(services::test_config))
        .route("/request", get(requests::list).post(requests::create))
        .route(
            "/request/{id}",
            get(requests::get)
                .put(requests::update)
                .delete(requests::delete),
        )
        .route(
            "/service/{id}",
            get(services::get)
                .put(services::update)
                .delete(services::delete),
        )
        .route("/status", get(dashboard::status))
        .route("/library", get(dashboard::library))
        .route(
            "/library/{service_id}/{remote_id}",
            get(dashboard::library_item).put(dashboard::update_library_item),
        )
        .route("/search", get(dashboard::search))
        .route("/sync", post(sync::sync_indexers))
}
