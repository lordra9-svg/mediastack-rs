use std::time::Duration;

use crate::state::AppState;

/// Runs non-forced Prowlarr application syncs on a fixed interval.
///
/// The first sync happens after one full interval, never immediately at startup.
pub async fn run(state: AppState, interval: Duration) {
    loop {
        tokio::time::sleep(interval).await;
        let results = match state.registry.sync_prowlarr_applications(false).await {
            Ok(results) => results,
            Err(error) => {
                tracing::warn!(%error, "scheduled Prowlarr application sync failed");
                continue;
            }
        };
        if results.is_empty() {
            tracing::debug!(
                "scheduled Prowlarr application sync skipped: no enabled Prowlarr services"
            );
            continue;
        }
        let failed_services = results.iter().filter(|entry| entry.error.is_some()).count();
        let failed_remote: u128 = results
            .iter()
            .filter_map(|entry| entry.result.as_ref())
            .filter_map(|value| value.get("failed"))
            .filter_map(serde_json::Value::as_u64)
            .map(u128::from)
            .sum();
        tracing::info!(
            service_count = results.len(),
            failed_services,
            failed_remote,
            "scheduled Prowlarr application sync completed"
        );
        for entry in &results {
            if let Some(error) = &entry.error {
                tracing::warn!(
                    service = %entry.service_name,
                    %error,
                    "scheduled Prowlarr application sync service error"
                );
            }
        }
    }
}
