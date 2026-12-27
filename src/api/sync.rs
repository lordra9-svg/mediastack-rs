use axum::Json;
use axum::extract::State;
use serde::Deserialize;

use crate::AppState;
use crate::error::ApiError;
use crate::models::ProwlarrSyncResult;

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncRequest {
    #[serde(default)]
    pub force_sync: bool,
}

pub async fn sync_indexers(
    State(state): State<AppState>,
    body: Option<Json<SyncRequest>>,
) -> Result<Json<Vec<ProwlarrSyncResult>>, ApiError> {
    let force_sync = body
        .map(|Json(request)| request.force_sync)
        .unwrap_or(false);
    let results = state
        .registry
        .sync_prowlarr_applications(force_sync)
        .await?;

    Ok(Json(results))
}
