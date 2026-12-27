use std::time::Duration;

use reqwest::header::{ACCEPT, HeaderValue};
use reqwest::{Client, Url, redirect};
use serde_json::Value;

use crate::models::RemoteStatus;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryItemError {
    NotFound,
    Conflict,
    Other(String),
}

impl std::fmt::Display for LibraryItemError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(formatter, "service returned HTTP 404"),
            Self::Conflict => write!(formatter, "service returned HTTP 412"),
            Self::Other(message) => write!(formatter, "{message}"),
        }
    }
}

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

pub fn build_http_client() -> Client {
    Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .connect_timeout(CONNECT_TIMEOUT)
        .referer(false)
        .user_agent(concat!("mediastack-rs/", env!("CARGO_PKG_VERSION")))
        .redirect(redirect::Policy::custom(|attempt| {
            let Some(previous) = attempt.previous().last() else {
                return attempt.stop();
            };
            if same_origin(previous, attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .expect("static HTTP client configuration is valid")
}

fn same_origin(previous: &Url, next: &Url) -> bool {
    previous.scheme() == next.scheme()
        && previous.host_str() == next.host_str()
        && previous.port_or_known_default() == next.port_or_known_default()
}

pub fn normalize_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let url = Url::parse(trimmed).map_err(|_| "invalid service URL".to_string())?;

    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("invalid service URL".to_string());
    }

    Ok(url.as_str().trim_end_matches('/').to_string())
}

fn endpoint_url(base_url: &str, path: &str) -> Result<Url, String> {
    let base_url = normalize_base_url(base_url)?;
    let mut url = Url::parse(&base_url).map_err(|_| "invalid service URL".to_string())?;
    let base_path = url.path().trim_end_matches('/').to_string();
    url.set_path(&format!("{base_path}{path}"));
    Ok(url)
}

pub async fn fetch_status(
    client: &Client,
    base_url: &str,
    api_key: &str,
    kind: &str,
) -> Result<RemoteStatus, String> {
    let path = match kind {
        "radarr" | "sonarr" => "/api/v3/system/status",
        "lidarr" | "readarr" | "prowlarr" => "/api/v1/system/status",
        _ => return Err("unsupported service kind".to_string()),
    };
    let url = endpoint_url(base_url, path)?;
    let response = send_get(client, url, api_key).await?;
    let value = read_bounded_json(response, 1024 * 1024).await?;
    parse_status(&value)
}

pub async fn search_prowlarr(
    client: &Client,
    base_url: &str,
    api_key: &str,
    query: &str,
    limit: u32,
) -> Result<Vec<Value>, String> {
    let mut url = endpoint_url(base_url, "/api/v1/search")?;
    url.query_pairs_mut()
        .append_pair("query", query)
        .append_pair("limit", &limit.to_string());
    let response = send_get(client, url, api_key).await?;
    let value = read_bounded_json(response, 8 * 1024 * 1024).await?;
    value
        .as_array()
        .cloned()
        .ok_or_else(|| "service returned invalid search response".to_string())
}

pub async fn sync_prowlarr_applications(
    client: &Client,
    base_url: &str,
    api_key: &str,
    force_sync: bool,
) -> Result<Value, String> {
    let url = endpoint_url(base_url, "/api/v1/applications/sync")?;
    let mut headers = json_headers(api_key)?;
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let response = client
        .post(url)
        .headers(headers)
        .json(&serde_json::json!({ "forceSync": force_sync }))
        .send()
        .await
        .map_err(request_error)?;
    if !response.status().is_success() {
        return Err(format!(
            "service returned HTTP {}",
            response.status().as_u16()
        ));
    }
    let value = read_bounded_json(response, 4 * 1024 * 1024).await?;
    validate_prowlarr_sync_response(value)
}

fn validate_prowlarr_sync_response(value: Value) -> Result<Value, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "service returned invalid sync response".to_string())?;
    if !object.get("applications").is_some_and(Value::is_array) {
        return Err("service returned invalid sync response".to_string());
    }
    for counter in ["added", "updated", "removed", "skipped", "failed"] {
        if !object.get(counter).is_some_and(Value::is_u64) {
            return Err("service returned invalid sync response".to_string());
        }
    }
    Ok(value)
}

pub async fn fetch_library(
    client: &Client,
    base_url: &str,
    api_key: &str,
    kind: &str,
) -> Result<Vec<Value>, String> {
    let path = match kind {
        "radarr" => "/api/v3/movie",
        "sonarr" => "/api/v3/series",
        "lidarr" => "/api/v1/artist",
        "readarr" => "/api/v1/author",
        _ => return Err("unsupported service kind".to_string()),
    };
    let url = endpoint_url(base_url, path)?;
    let response = send_get(client, url, api_key).await?;
    let value = read_bounded_json(response, 8 * 1024 * 1024).await?;
    value
        .as_array()
        .cloned()
        .ok_or_else(|| "service returned invalid library response".to_string())
}

fn json_headers(api_key: &str) -> Result<reqwest::header::HeaderMap, String> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    let key = HeaderValue::from_str(api_key).map_err(|_| "invalid service API key".to_string())?;
    headers.insert("x-api-key", key);
    Ok(headers)
}

async fn send_get(client: &Client, url: Url, api_key: &str) -> Result<reqwest::Response, String> {
    let headers = json_headers(api_key)?;
    let response = client
        .get(url)
        .headers(headers)
        .send()
        .await
        .map_err(request_error)?;

    if !response.status().is_success() {
        return Err(format!(
            "service returned HTTP {}",
            response.status().as_u16()
        ));
    }

    Ok(response)
}

fn library_item_path(kind: &str, remote_id: i64) -> Result<String, String> {
    let collection = match kind {
        "radarr" => "/api/v3/movie",
        "sonarr" => "/api/v3/series",
        "lidarr" => "/api/v1/artist",
        "readarr" => "/api/v1/author",
        _ => return Err("unsupported service kind".to_string()),
    };
    Ok(format!("{collection}/{remote_id}"))
}

fn library_item_status_error(status: reqwest::StatusCode) -> LibraryItemError {
    if status == reqwest::StatusCode::NOT_FOUND {
        LibraryItemError::NotFound
    } else if status == reqwest::StatusCode::PRECONDITION_FAILED {
        LibraryItemError::Conflict
    } else {
        LibraryItemError::Other(format!("service returned HTTP {}", status.as_u16()))
    }
}

async fn fetch_library_item_with_etag(
    client: &Client,
    base_url: &str,
    api_key: &str,
    kind: &str,
    remote_id: i64,
) -> Result<(Value, Option<String>), LibraryItemError> {
    let path = library_item_path(kind, remote_id).map_err(LibraryItemError::Other)?;
    let url = endpoint_url(base_url, &path).map_err(LibraryItemError::Other)?;
    let headers = json_headers(api_key).map_err(LibraryItemError::Other)?;
    let response = client
        .get(url)
        .headers(headers)
        .send()
        .await
        .map_err(|error| LibraryItemError::Other(request_error(error)))?;
    if !response.status().is_success() {
        return Err(library_item_status_error(response.status()));
    }
    let etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|value| value.to_str().ok())
        .and_then(strong_etag)
        .map(str::to_string);
    let resource = read_bounded_json(response, 1024 * 1024)
        .await
        .map_err(LibraryItemError::Other)?;
    Ok((resource, etag))
}

pub async fn fetch_library_item(
    client: &Client,
    base_url: &str,
    api_key: &str,
    kind: &str,
    remote_id: i64,
) -> Result<Value, LibraryItemError> {
    let (resource, _) =
        fetch_library_item_with_etag(client, base_url, api_key, kind, remote_id).await?;
    Ok(resource)
}

pub async fn fetch_library_item_for_update(
    client: &Client,
    base_url: &str,
    api_key: &str,
    kind: &str,
    remote_id: i64,
) -> Result<(Value, Option<String>), LibraryItemError> {
    fetch_library_item_with_etag(client, base_url, api_key, kind, remote_id).await
}

fn strong_etag(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.len() < 2
        || trimmed.starts_with("W/")
        || !trimmed.starts_with('"')
        || !trimmed.ends_with('"')
    {
        None
    } else {
        Some(trimmed)
    }
}

pub fn prepare_library_item_update(
    mut resource: Value,
    remote_id: i64,
    monitored: bool,
) -> Result<Value, LibraryItemError> {
    let object = resource.as_object_mut().ok_or_else(|| {
        LibraryItemError::Other("service returned invalid library item".to_string())
    })?;
    if object.get("id").and_then(Value::as_i64) != Some(remote_id) {
        return Err(LibraryItemError::Other(
            "service returned an unexpected library item".to_string(),
        ));
    }
    object.insert("monitored".to_string(), Value::Bool(monitored));
    Ok(resource)
}

pub async fn put_library_item(
    client: &Client,
    base_url: &str,
    api_key: &str,
    kind: &str,
    remote_id: i64,
    resource: &Value,
    etag: Option<&str>,
) -> Result<Value, LibraryItemError> {
    let path = library_item_path(kind, remote_id).map_err(LibraryItemError::Other)?;
    let url = endpoint_url(base_url, &path).map_err(LibraryItemError::Other)?;
    let mut headers = json_headers(api_key).map_err(LibraryItemError::Other)?;
    headers.insert(
        reqwest::header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    if let Some(etag) = etag {
        let value = HeaderValue::from_str(etag)
            .map_err(|_| LibraryItemError::Other("service returned an invalid ETag".to_string()))?;
        headers.insert(reqwest::header::IF_MATCH, value);
    }
    let response = client
        .put(url)
        .headers(headers)
        .json(resource)
        .send()
        .await
        .map_err(|error| LibraryItemError::Other(request_error(error)))?;
    if !response.status().is_success() {
        return Err(library_item_status_error(response.status()));
    }
    read_bounded_json(response, 1024 * 1024)
        .await
        .map_err(LibraryItemError::Other)
}

async fn read_bounded_json(response: reqwest::Response, max_bytes: usize) -> Result<Value, String> {
    let mut bytes = Vec::new();
    let mut response = response;

    while let Some(chunk) = response.chunk().await.map_err(request_error)? {
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err("service response is too large".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }

    serde_json::from_slice(&bytes).map_err(|_| "service returned invalid JSON".to_string())
}

fn request_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "service request timed out".to_string()
    } else if error.is_connect() {
        "could not connect to service".to_string()
    } else {
        "service request failed".to_string()
    }
}

fn parse_status(value: &Value) -> Result<RemoteStatus, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "service response did not match status resource".to_string())?;
    let app_name = object
        .get("appName")
        .and_then(Value::as_str)
        .ok_or_else(|| "service response did not match status resource".to_string())?;
    let instance_name = object
        .get("instanceName")
        .and_then(Value::as_str)
        .ok_or_else(|| "service response did not match status resource".to_string())?;
    let version = object
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| "service response did not match status resource".to_string())?;
    let migration_version = object
        .get("migrationVersion")
        .and_then(Value::as_i64)
        .ok_or_else(|| "service response did not match status resource".to_string())?;

    Ok(RemoteStatus {
        app_name: app_name.to_string(),
        instance_name: instance_name.to_string(),
        version: version.to_string(),
        migration_version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_base_urls_and_rejects_unsafe_parts() {
        assert_eq!(
            normalize_base_url(" http://localhost:7878/ ").unwrap(),
            "http://localhost:7878"
        );
        assert_eq!(
            normalize_base_url("https://media.example/radarr/").unwrap(),
            "https://media.example/radarr"
        );
        assert!(normalize_base_url("ftp://example.test").is_err());
        assert!(normalize_base_url("http://user:pass@example.test").is_err());
        assert!(normalize_base_url("http://example.test?token=1").is_err());
        assert!(normalize_base_url("http://example.test#fragment").is_err());
        assert!(normalize_base_url("not a url").is_err());
    }

    #[test]
    fn builds_endpoints_with_base_path_and_query() {
        let url = endpoint_url("https://media.example/arr", "/api/v3/system/status").unwrap();
        assert_eq!(
            url.as_str(),
            "https://media.example/arr/api/v3/system/status"
        );
        let mut search = endpoint_url("http://localhost:9696/", "/api/v1/search").unwrap();
        search.query_pairs_mut().append_pair("query", "test");
        assert_eq!(
            search.as_str(),
            "http://localhost:9696/api/v1/search?query=test"
        );
    }

    #[test]
    fn validates_sync_response_shape_and_counters() {
        let valid = serde_json::json!({
            "applications": [],
            "added": 1,
            "updated": 0,
            "removed": 0,
            "skipped": 2,
            "failed": 0
        });
        assert_eq!(
            validate_prowlarr_sync_response(valid.clone()).unwrap(),
            valid
        );
        assert!(
            validate_prowlarr_sync_response(serde_json::json!({
                "applications": [],
                "added": 1
            }))
            .is_err()
        );
        assert!(
            validate_prowlarr_sync_response(serde_json::json!({
                "added": 1,
                "updated": 0,
                "removed": 0,
                "skipped": 0,
                "failed": 0
            }))
            .is_err()
        );
        assert!(
            validate_prowlarr_sync_response(serde_json::json!({
                "applications": [],
                "added": -1,
                "updated": 0,
                "removed": 0,
                "skipped": 0,
                "failed": 0
            }))
            .is_err()
        );
    }

    #[test]
    fn validates_status_resource_shape() {
        let status = parse_status(&serde_json::json!({
            "appName": "Radarr",
            "instanceName": "radarr-rs",
            "version": "0.1.0",
            "migrationVersion": 3
        }))
        .unwrap();
        assert_eq!(status.app_name, "Radarr");
        assert_eq!(status.migration_version, 3);
        assert!(parse_status(&serde_json::json!({"appName": "Radarr"})).is_err());
        assert!(parse_status(&serde_json::json!([])).is_err());
    }

    #[test]
    fn builds_library_item_paths_and_maps_not_found() {
        assert_eq!(library_item_path("radarr", 7).unwrap(), "/api/v3/movie/7");
        assert_eq!(library_item_path("sonarr", 8).unwrap(), "/api/v3/series/8");
        assert_eq!(library_item_path("lidarr", 9).unwrap(), "/api/v1/artist/9");
        assert_eq!(
            library_item_path("readarr", 10).unwrap(),
            "/api/v1/author/10"
        );
        assert!(library_item_path("prowlarr", 1).is_err());
        assert_eq!(
            library_item_status_error(reqwest::StatusCode::NOT_FOUND),
            LibraryItemError::NotFound
        );
        assert_eq!(
            library_item_status_error(reqwest::StatusCode::PRECONDITION_FAILED),
            LibraryItemError::Conflict
        );
        assert_eq!(
            library_item_status_error(reqwest::StatusCode::BAD_GATEWAY),
            LibraryItemError::Other("service returned HTTP 502".to_string())
        );
    }

    #[test]
    fn prepares_full_library_resource_updates() {
        let resource = serde_json::json!({
            "id": 7,
            "title": "The Matrix",
            "monitored": true,
            "tmdbId": 603
        });
        let prepared = prepare_library_item_update(resource, 7, false).unwrap();
        assert_eq!(prepared["id"], 7);
        assert_eq!(prepared["title"], "The Matrix");
        assert_eq!(prepared["tmdbId"], 603);
        assert_eq!(prepared["monitored"], false);
        assert!(prepare_library_item_update(serde_json::json!({"id": 8}), 7, false).is_err());
        assert!(prepare_library_item_update(serde_json::json!([]), 7, false).is_err());
        assert_eq!(strong_etag(" \"v1\" "), Some("\"v1\""));
        assert_eq!(strong_etag("W/\"v1\""), None);
        assert_eq!(strong_etag(""), None);
        assert_eq!(strong_etag("*"), None);
        assert_eq!(strong_etag("v1"), None);
        assert_eq!(strong_etag("\"v1"), None);
    }

    #[test]
    fn rejects_cross_origin_redirect_pairs() {
        let previous = Url::parse("https://a.example/api").unwrap();
        let same = Url::parse("https://a.example/next").unwrap();
        let other_host = Url::parse("https://b.example/next").unwrap();
        let other_scheme = Url::parse("http://a.example/next").unwrap();
        let other_port = Url::parse("https://a.example:444/next").unwrap();
        assert!(same_origin(&previous, &same));
        assert!(!same_origin(&previous, &other_host));
        assert!(!same_origin(&previous, &other_scheme));
        assert!(!same_origin(&previous, &other_port));
    }
}
