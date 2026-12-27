pub mod api;
pub mod bootstrap;
pub mod client;
pub mod config;
pub mod db;
pub mod error;
pub mod models;
pub mod repositories;
pub mod services;
pub mod state;
pub mod sync_scheduler;

use axum::Router;
use axum::middleware;
use tower_http::trace::TraceLayer;

pub use state::AppState;

pub fn build_app(state: AppState) -> Router {
    let protected = api::protected_router().layer(middleware::from_fn_with_state(
        state.clone(),
        api::auth::require_auth,
    ));

    Router::new()
        .route("/", axum::routing::get(api::ui::index))
        .route("/assets/app.js", axum::routing::get(api::ui::app_js))
        .route(
            "/assets/styles.css",
            axum::routing::get(api::ui::styles_css),
        )
        .route("/health", axum::routing::get(api::system::health))
        .nest("/api/v1", api::public_router().merge(protected))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
