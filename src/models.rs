use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ManagedService {
    pub id: i64,
    pub version: i64,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub api_key: String,
    pub enable: bool,
    pub priority: i32,
    pub added: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MediaRequest {
    pub id: i64,
    pub version: i64,
    pub kind: String,
    pub title: String,
    pub year: Option<i32>,
    pub service_id: Option<i64>,
    pub remote_id: Option<i64>,
    pub status: String,
    pub note: Option<String>,
    pub added: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RequestQueue {
    pub history_id: String,
    pub session_id: Option<i64>,
    pub requests: Vec<MediaRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatus {
    pub app_name: String,
    pub instance_name: String,
    pub version: String,
    pub migration_version: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    pub service_id: i64,
    pub service_name: String,
    pub kind: String,
    pub remote_id: i64,
    pub title: String,
    pub year: Option<i32>,
    pub monitored: Option<bool>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryDetail {
    pub service_id: i64,
    pub service_version: i64,
    pub service_name: String,
    pub kind: String,
    pub remote_id: i64,
    pub title: String,
    pub year: Option<i32>,
    pub monitored: Option<bool>,
    pub path: Option<String>,
    pub overview: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryGroup {
    pub service_id: i64,
    pub service_name: String,
    pub kind: String,
    pub items: Vec<LibraryItem>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryResponse {
    pub groups: Vec<LibraryGroup>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub groups_truncated: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatus {
    pub service_id: i64,
    pub name: String,
    pub kind: String,
    pub healthy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub migration_version: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProwlarrSyncResult {
    pub service_id: i64,
    pub service_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnifiedSearchResult {
    pub service_id: i64,
    pub service_name: String,
    pub release: Value,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemResource {
    pub app_name: &'static str,
    pub instance_name: &'static str,
    pub version: &'static str,
    pub build_time: String,
    pub is_debug: bool,
    pub is_production: bool,
    pub is_admin: bool,
    pub is_user_interactive: bool,
    pub startup_path: String,
    pub app_data: String,
    pub os_name: &'static str,
    pub os_version: String,
    pub is_net_core: bool,
    pub is_linux: bool,
    pub is_osx: bool,
    pub is_windows: bool,
    pub is_docker: bool,
    pub is_containerized: bool,
    pub mode: &'static str,
    pub branch: &'static str,
    pub database_type: &'static str,
    pub database_version: &'static str,
    pub authentication: &'static str,
    pub migration_version: i32,
    pub versioned_mutations: bool,
    pub library_item_mutations: bool,
    pub url_base: &'static str,
    pub runtime_version: &'static str,
    pub runtime_name: &'static str,
    pub start_time: String,
    pub package_version: &'static str,
    pub package_author: &'static str,
    pub package_update_mechanism: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_update_mechanism_message: Option<String>,
}
