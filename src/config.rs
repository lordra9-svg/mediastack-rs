use std::env;
use std::env::VarError;

use anyhow::{Context, Result};

const MIN_SYNC_INTERVAL_SECONDS: u64 = 60;

#[derive(Clone, Debug)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub database_url: String,
    pub api_key: Option<String>,
    pub secure_cookies: bool,
    pub sync_interval_seconds: Option<u64>,
}

fn parse_sync_interval(raw: Option<&str>) -> Result<Option<u64>> {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let seconds = raw
        .parse::<u64>()
        .context("MEDIASTACK_RS_SYNC_INTERVAL_SECONDS must be a number")?;
    if seconds == 0 {
        return Ok(None);
    }
    if seconds < MIN_SYNC_INTERVAL_SECONDS {
        anyhow::bail!(
            "MEDIASTACK_RS_SYNC_INTERVAL_SECONDS must be at least {MIN_SYNC_INTERVAL_SECONDS} seconds (or 0 to disable)"
        );
    }
    Ok(Some(seconds))
}

fn sync_interval_from_env() -> Result<Option<u64>> {
    match env::var("MEDIASTACK_RS_SYNC_INTERVAL_SECONDS") {
        Ok(value) => parse_sync_interval(Some(&value)),
        Err(VarError::NotPresent) => Ok(None),
        Err(VarError::NotUnicode(_)) => {
            anyhow::bail!("MEDIASTACK_RS_SYNC_INTERVAL_SECONDS must be valid Unicode")
        }
    }
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let host = env::var("MEDIASTACK_RS_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
        let port = env::var("MEDIASTACK_RS_PORT")
            .ok()
            .map(|value| {
                value
                    .parse::<u16>()
                    .context("MEDIASTACK_RS_PORT must be a number")
            })
            .transpose()?
            .unwrap_or(7979);
        let database_url = env::var("MEDIASTACK_RS_DATABASE_URL")
            .unwrap_or_else(|_| "sqlite://data/mediastack-rs.db?mode=rwc".to_string());
        let api_key = env::var("MEDIASTACK_RS_API_KEY").ok();
        let secure_cookies = env::var("MEDIASTACK_RS_SECURE_COOKIES")
            .map(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);
        let sync_interval_seconds = sync_interval_from_env()?;

        Ok(Self {
            host,
            port,
            database_url,
            api_key,
            secure_cookies,
            sync_interval_seconds,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_interval_defaults_disabled_and_rejects_too_small_or_invalid_values() {
        assert_eq!(parse_sync_interval(None).unwrap(), None);
        assert_eq!(parse_sync_interval(Some("  ")).unwrap(), None);
        assert_eq!(parse_sync_interval(Some("0")).unwrap(), None);
        assert_eq!(parse_sync_interval(Some("60")).unwrap(), Some(60));
        assert_eq!(parse_sync_interval(Some(" 900 ")).unwrap(), Some(900));
        assert!(parse_sync_interval(Some("59")).is_err());
        assert!(parse_sync_interval(Some("abc")).is_err());
        assert!(parse_sync_interval(Some("-1")).is_err());
    }
}
