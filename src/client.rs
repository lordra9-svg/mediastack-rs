use std::time::Duration;

use reqwest::header::{ACCEPT, HeaderValue};
use reqwest::{Client, Url, redirect};
use serde_json::Value;

use crate::models::RemoteStatus;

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

const MAX_LIBRARY_ITEMS: usize = 5000;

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
    let mut items = value
        .as_array()
        .cloned()
        .ok_or_else(|| "service returned invalid library response".to_string())?;
    items.truncate(MAX_LIBRARY_ITEMS);
    Ok(items)
}

async fn send_get(client: &Client, url: Url, api_key: &str) -> Result<reqwest::Response, String> {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    let key = HeaderValue::from_str(api_key).map_err(|_| "invalid service API key".to_string())?;
    headers.insert("x-api-key", key);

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
