use axum::Json;
use axum::extract::State;

use crate::AppState;
use crate::models::SystemResource;

pub async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

pub async fn status(State(state): State<AppState>) -> Json<SystemResource> {
    let started_at = state
        .started_at
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default();
    let startup_path = std::env::current_dir()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let app_data = std::env::var("MEDIASTACK_RS_APPDATA").unwrap_or_else(|_| "data".to_string());
    let build_time = env!("BUILD_TIMESTAMP")
        .parse::<i64>()
        .ok()
        .and_then(|seconds| time::OffsetDateTime::from_unix_timestamp(seconds).ok())
        .and_then(|timestamp| {
            timestamp
                .format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_else(|| started_at.clone());
    let os_version = detect_os_version();

    Json(SystemResource {
        app_name: "MediaStack",
        instance_name: "mediastack-rs",
        version: env!("CARGO_PKG_VERSION"),
        build_time,
        is_debug: cfg!(debug_assertions),
        is_production: !cfg!(debug_assertions),
        is_admin: false,
        is_user_interactive: false,
        startup_path,
        app_data,
        os_name: std::env::consts::OS,
        os_version,
        is_net_core: false,
        is_linux: cfg!(target_os = "linux"),
        is_osx: cfg!(target_os = "macos"),
        is_windows: cfg!(target_os = "windows"),
        is_docker: false,
        is_containerized: false,
        mode: "console",
        branch: "main",
        database_type: "sqLite",
        database_version: "3",
        authentication: "forms",
        migration_version: state.migration_version,
        versioned_mutations: true,
        library_item_mutations: true,
        url_base: "",
        runtime_version: env!("CARGO_PKG_VERSION"),
        runtime_name: "rust",
        start_time: started_at,
        package_version: env!("CARGO_PKG_VERSION"),
        package_author: "Lordra9",
        package_update_mechanism: "external",
        package_update_mechanism_message: None,
    })
}

fn detect_os_version() -> String {
    #[cfg(target_os = "linux")]
    {
        if let Ok(contents) = std::fs::read_to_string("/etc/os-release") {
            for line in contents.lines() {
                if let Some(value) = line.strip_prefix("PRETTY_NAME=") {
                    let value = value.trim().trim_matches('"');

                    if !value.is_empty() {
                        return value.to_string();
                    }
                }
            }
        }

        if let Ok(version) = std::fs::read_to_string("/proc/sys/kernel/osrelease") {
            let version = version.trim();

            if !version.is_empty() {
                return version.to_string();
            }
        }

        "Linux".to_string()
    }

    #[cfg(not(target_os = "linux"))]
    {
        "unknown".to_string()
    }
}
