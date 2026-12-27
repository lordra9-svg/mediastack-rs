use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde::Serialize;
use servarr_secret::is_masked_secret;

use super::{ServiceError, ValidationError, now_rfc3339};
use crate::client::{self, build_http_client};
use crate::models::{
    LibraryDetail, LibraryGroup, LibraryItem, LibraryResponse, ManagedService, ProwlarrSyncResult,
    ServiceStatus, UnifiedSearchResult,
};
use crate::repositories::{RepositoryError, ServiceFields, ServiceRepository};

const OUTBOUND_CONCURRENCY: usize = 4;
const TEST_CONCURRENCY: usize = 2;
const SLOT_WAIT: Duration = Duration::from_secs(30);
const MAX_AGGREGATE_RESULTS: usize = 2000;
const MAX_LIBRARY_ITEMS: usize = 5000;
const MAX_LIBRARY_BYTES_PER_SERVICE: usize = 1024 * 1024;
const MAX_AGGREGATE_LIBRARY_ITEMS: usize = 20_000;
const MAX_AGGREGATE_LIBRARY_BYTES: usize = 4 * 1024 * 1024;
const LIBRARY_CONCURRENCY: usize = 2;
const LIBRARY_REQUEST_CONCURRENCY: usize = 2;
const LIBRARY_KINDS: &[&str] = &["radarr", "sonarr", "lidarr", "readarr"];
const SERVICE_KINDS: &[&str] = &["radarr", "sonarr", "lidarr", "readarr", "prowlarr"];

#[derive(Debug, Clone, Default)]
pub struct ServiceInput {
    pub id: Option<i64>,
    pub version: Option<i64>,
    pub name: Option<String>,
    pub kind: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub enable: Option<bool>,
    pub priority: Option<i32>,
}

#[derive(Debug, Clone, Default)]
pub struct LibraryItemUpdate {
    pub version: Option<i64>,
    pub monitored: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceTestResult {
    pub valid: bool,
    pub tested: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub migration_version: Option<i64>,
}

pub struct ServiceRegistry {
    repository: Arc<dyn ServiceRepository>,
    client: reqwest::Client,
    slots: Arc<tokio::sync::Semaphore>,
    library_slots: Arc<tokio::sync::Semaphore>,
    library_requests: Arc<tokio::sync::Semaphore>,
    test_slots: Arc<tokio::sync::Semaphore>,
    service_write_gates: std::sync::Mutex<HashMap<i64, Weak<tokio::sync::Mutex<()>>>>,
}

impl ServiceRegistry {
    pub fn new(repository: Arc<dyn ServiceRepository>) -> Self {
        Self {
            repository,
            client: build_http_client(),
            slots: Arc::new(tokio::sync::Semaphore::new(OUTBOUND_CONCURRENCY)),
            library_slots: Arc::new(tokio::sync::Semaphore::new(LIBRARY_CONCURRENCY)),
            library_requests: Arc::new(tokio::sync::Semaphore::new(LIBRARY_REQUEST_CONCURRENCY)),
            test_slots: Arc::new(tokio::sync::Semaphore::new(TEST_CONCURRENCY)),
            service_write_gates: std::sync::Mutex::new(HashMap::new()),
        }
    }

    pub async fn list(&self) -> Result<Vec<ManagedService>, ServiceError> {
        Ok(self.repository.list().await?)
    }

    pub async fn get(&self, id: i64) -> Result<ManagedService, ServiceError> {
        self.repository
            .get(id)
            .await?
            .ok_or_else(|| ServiceError::NotFound(format!("service {id} was not found")))
    }

    pub async fn create(&self, input: ServiceInput) -> Result<ManagedService, ServiceError> {
        let fields = validate_create(input)?;
        let name = fields.name.clone();
        match self.repository.create(fields, &now_rfc3339()).await {
            Ok(service) => Ok(service),
            Err(RepositoryError::Conflict) => Err(duplicate_name_error(name)),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn update(
        &self,
        id: i64,
        input: ServiceInput,
    ) -> Result<ManagedService, ServiceError> {
        let existing = self.get(id).await?;
        if let Some(expected_version) = input.version {
            if expected_version <= 0 {
                return Err(ServiceError::Validation(vec![ValidationError::new(
                    "version",
                    "Version must be positive",
                )]));
            }
            if expected_version != existing.version {
                return Err(ServiceError::Conflict(
                    "service was changed by another request; reload and try again".to_string(),
                ));
            }
        }
        let base_url = match input.base_url {
            Some(value) => value,
            None => existing.base_url.clone(),
        };
        let destination_changed = match client::normalize_base_url(&base_url) {
            Ok(value) => value != existing.base_url,
            Err(_) => false,
        };
        let key_supplied = input
            .api_key
            .as_deref()
            .map(str::trim)
            .is_some_and(|value| !value.is_empty() && !is_masked_secret(value));
        let api_key = match input.api_key {
            Some(value) if is_masked_secret(&value) => existing.api_key.clone(),
            Some(value) => value,
            None => existing.api_key.clone(),
        };
        let resolved = ServiceInput {
            id: None,
            version: None,
            name: input.name.or(Some(existing.name)),
            kind: input.kind.or(Some(existing.kind)),
            base_url: Some(base_url),
            api_key: Some(api_key),
            enable: input.enable.or(Some(existing.enable)),
            priority: input.priority.or(Some(existing.priority)),
        };
        let fields = validate_create(resolved)?;
        if destination_changed && !key_supplied {
            return Err(ServiceError::Validation(vec![ValidationError::new(
                "apiKey",
                "Enter the API key again when changing the base URL",
            )]));
        }
        let name = fields.name.clone();
        let write_gate = self.service_write_gate(id);
        let _write_gate = write_gate.lock().await;
        match self
            .repository
            .update(id, fields, existing.version, &now_rfc3339())
            .await
        {
            Ok(Some(service)) => Ok(service),
            Ok(None) => {
                if self.repository.get(id).await?.is_some() {
                    Err(ServiceError::Conflict(
                        "service was changed by another request; reload and try again".to_string(),
                    ))
                } else {
                    Err(ServiceError::NotFound(format!(
                        "service {id} was not found"
                    )))
                }
            }
            Err(RepositoryError::Conflict) => Err(duplicate_name_error(name)),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn delete(&self, id: i64, expected_version: Option<i64>) -> Result<(), ServiceError> {
        if let Some(expected_version) = expected_version
            && expected_version <= 0
        {
            return Err(ServiceError::Validation(vec![ValidationError::new(
                "version",
                "Version must be positive",
            )]));
        }
        let write_gate = self.service_write_gate(id);
        let _write_gate = write_gate.lock().await;
        if let Some(expected_version) = expected_version {
            if self
                .repository
                .delete_if_version(id, expected_version)
                .await?
            {
                return Ok(());
            }
            if self.repository.get(id).await?.is_some() {
                return Err(ServiceError::Conflict(
                    "service was changed by another request; reload and try again".to_string(),
                ));
            }
            return Err(ServiceError::NotFound(format!(
                "service {id} was not found"
            )));
        }

        if self.repository.delete(id).await? {
            Ok(())
        } else {
            Err(ServiceError::NotFound(format!(
                "service {id} was not found"
            )))
        }
    }

    pub async fn test_config(
        &self,
        input: ServiceInput,
    ) -> Result<ServiceTestResult, ServiceError> {
        let existing_id = input.id;
        let existing = match existing_id {
            Some(id) => Some(self.get(id).await?),
            None => None,
        };
        let existing_version = existing.as_ref().map(|service| service.version);
        let key_supplied = input
            .api_key
            .as_deref()
            .map(str::trim)
            .is_some_and(|value| !value.is_empty() && !is_masked_secret(value));
        let borrowed_key = existing.is_some() && !key_supplied;
        let resolved = if let Some(existing) = existing {
            if let Some(expected_version) = input.version {
                if expected_version <= 0 {
                    return Err(ServiceError::Validation(vec![ValidationError::new(
                        "version",
                        "Version must be positive",
                    )]));
                }
                if expected_version != existing.version {
                    return Err(ServiceError::Conflict(
                        "service was changed by another request; reload and test again".to_string(),
                    ));
                }
            }
            if !existing.enable && !key_supplied {
                return Err(ServiceError::Validation(vec![ValidationError::new(
                    "apiKey",
                    "Enter the API key to test a disabled service",
                )]));
            }
            let base_url = match input.base_url {
                Some(value) => value,
                None => existing.base_url.clone(),
            };
            let destination_changed = match client::normalize_base_url(&base_url) {
                Ok(value) => value != existing.base_url,
                Err(_) => false,
            };
            if destination_changed && !key_supplied {
                return Err(ServiceError::Validation(vec![ValidationError::new(
                    "apiKey",
                    "Enter the API key again when changing the base URL",
                )]));
            }
            let kind_changed = input.kind.as_deref().is_some_and(|raw| {
                SERVICE_KINDS
                    .iter()
                    .find(|candidate| candidate.eq_ignore_ascii_case(raw.trim()))
                    .is_some_and(|kind| *kind != existing.kind.as_str())
            });
            if kind_changed && !key_supplied {
                return Err(ServiceError::Validation(vec![ValidationError::new(
                    "apiKey",
                    "Enter the API key to test a different service kind",
                )]));
            }
            let api_key = match input.api_key {
                Some(value) if is_masked_secret(&value) => existing.api_key.clone(),
                Some(value) if !value.trim().is_empty() => value,
                _ => existing.api_key.clone(),
            };
            ServiceInput {
                id: None,
                version: None,
                name: input.name.or(Some(existing.name)),
                kind: input.kind.or(Some(existing.kind)),
                base_url: Some(base_url),
                api_key: Some(api_key),
                enable: input.enable.or(Some(existing.enable)),
                priority: input.priority.or(Some(existing.priority)),
            }
        } else {
            input
        };
        let fields = validate_create(resolved)?;
        let service = ManagedService {
            id: 0,
            version: 0,
            name: fields.name,
            kind: fields.kind,
            base_url: fields.base_url,
            api_key: fields.api_key,
            enable: fields.enable,
            priority: fields.priority,
            added: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
        };

        let _permit =
            match tokio::time::timeout(SLOT_WAIT, self.test_slots.clone().acquire_owned()).await {
                Ok(Ok(permit)) => permit,
                _ => {
                    return Err(ServiceError::BadGateway(
                        "service test service is busy; try again".to_string(),
                    ));
                }
            };

        if let (Some(id), Some(version)) = (existing_id, existing_version) {
            let current = self.get(id).await?;
            if current.version != version {
                return Err(ServiceError::Conflict(
                    "service was changed while waiting to test; reload and try again".to_string(),
                ));
            }
            if borrowed_key && !current.enable {
                return Err(ServiceError::Conflict(
                    "service was disabled while waiting to test; reload and try again".to_string(),
                ));
            }
        }

        match client::fetch_status(
            &self.client,
            &service.base_url,
            &service.api_key,
            &service.kind,
        )
        .await
        {
            Ok(status) => Ok(ServiceTestResult {
                valid: true,
                tested: true,
                message: "Connection successful".to_string(),
                app_name: Some(status.app_name),
                version: Some(status.version),
                migration_version: Some(status.migration_version),
            }),
            Err(error) => Err(ServiceError::Validation(vec![ValidationError::new(
                "baseUrl",
                format!("Could not connect to service: {error}"),
            )])),
        }
    }

    pub async fn status(&self) -> Result<Vec<ServiceStatus>, ServiceError> {
        let matching: Vec<ManagedService> = self
            .repository
            .list()
            .await?
            .into_iter()
            .filter(|service| service.enable)
            .collect();

        if matching.is_empty() {
            return Ok(Vec::new());
        }

        let mut tasks = tokio::task::JoinSet::new();
        let mut expected = 0usize;
        for (position, service) in matching.into_iter().enumerate() {
            expected += 1;
            let slots = self.slots.clone();
            let repository = self.repository.clone();
            let client = self.client.clone();
            tasks.spawn(async move {
                let result = load_and_fetch_status(&slots, &repository, &client, &service).await;
                let (healthy, status, error) = match result {
                    Ok(status) => (true, Some(status), None),
                    Err(error) => (false, None, Some(error)),
                };
                (
                    position,
                    ServiceStatus {
                        service_id: service.id,
                        name: service.name,
                        kind: service.kind,
                        healthy,
                        app_name: status.as_ref().map(|status| status.app_name.clone()),
                        version: status.as_ref().map(|status| status.version.clone()),
                        migration_version: status.as_ref().map(|status| status.migration_version),
                        error,
                    },
                )
            });
        }

        let mut collected = Vec::with_capacity(expected);
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok(value) => collected.push(value),
                Err(error) => {
                    tracing::warn!(%error, "a service status task failed");
                }
            }
        }
        collected.sort_by_key(|(position, _)| *position);

        Ok(collected.into_iter().map(|(_, status)| status).collect())
    }

    pub async fn library(
        &self,
        kind: Option<&str>,
        query: Option<&str>,
    ) -> Result<(LibraryResponse, tokio::sync::OwnedSemaphorePermit), ServiceError> {
        let admission = self
            .library_requests
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                ServiceError::TooManyRequests("library service is busy; try again".to_string())
            })?;
        let mut errors = Vec::new();
        let kind_filter = match kind.map(str::trim).filter(|value| !value.is_empty()) {
            Some(raw) => match LIBRARY_KINDS
                .iter()
                .find(|candidate| candidate.eq_ignore_ascii_case(raw))
            {
                Some(canonical) => Some((*canonical).to_string()),
                None => {
                    errors.push(
                        ValidationError::new(
                            "kind",
                            format!("Kind must be one of {}", LIBRARY_KINDS.join(", ")),
                        )
                        .with_attempted(raw),
                    );
                    None
                }
            },
            None => None,
        };
        let query = query.map(str::trim).filter(|value| !value.is_empty());
        if query.is_some_and(|value| value.chars().count() > 200) {
            errors.push(ValidationError::new(
                "query",
                "Search query must be at most 200 characters",
            ));
        }
        if !errors.is_empty() {
            return Err(ServiceError::Validation(errors));
        }

        let matching: Vec<ManagedService> = self
            .repository
            .list()
            .await?
            .into_iter()
            .filter(|service| {
                service.enable
                    && LIBRARY_KINDS.contains(&service.kind.as_str())
                    && kind_filter
                        .as_ref()
                        .is_none_or(|kind| kind == &service.kind)
            })
            .collect();
        if matching.is_empty() {
            return Ok((
                LibraryResponse {
                    groups: Vec::new(),
                    groups_truncated: false,
                },
                admission,
            ));
        }

        let mut tasks = tokio::task::JoinSet::new();
        let mut expected = 0usize;
        for (position, service) in matching.into_iter().enumerate() {
            expected += 1;
            let slots = self.library_slots.clone();
            let repository = self.repository.clone();
            let client = self.client.clone();
            let query = query.map(str::to_string);
            tasks.spawn(async move {
                let result = async {
                    let _permit = match tokio::time::timeout(SLOT_WAIT, slots.acquire_owned()).await
                    {
                        Ok(Ok(permit)) => permit,
                        Ok(Err(_)) => return Err("service limiter was closed".to_string()),
                        Err(_) => return Err("timed out waiting for a service slot".to_string()),
                    };
                    match repository.get(service.id).await {
                        Ok(Some(current))
                            if current.enable
                                && LIBRARY_KINDS.contains(&current.kind.as_str())
                                && current.version == service.version => {}
                        Ok(_) => {
                            return Err("service changed before the request was sent".to_string());
                        }
                        Err(_) => return Err("could not reload service settings".to_string()),
                    }
                    let resources = client::fetch_library(
                        &client,
                        &service.base_url,
                        &service.api_key,
                        &service.kind,
                    )
                    .await?;
                    collect_library_items(&service, resources, query.as_deref())
                }
                .await;

                let group = match result {
                    Ok((items, truncated)) => LibraryGroup {
                        service_id: service.id,
                        service_name: service.name,
                        kind: service.kind,
                        items,
                        truncated,
                        error: None,
                    },
                    Err(error) => LibraryGroup {
                        service_id: service.id,
                        service_name: service.name,
                        kind: service.kind,
                        items: Vec::new(),
                        truncated: false,
                        error: Some(error),
                    },
                };
                (position, group)
            });
        }

        let mut collected: Vec<(usize, LibraryGroup, usize)> = Vec::with_capacity(expected);
        let mut total_items = 0usize;
        let mut groups_truncated = false;
        let mut total_group_bytes = 0usize;
        let envelope_bytes = library_envelope_bytes(false).map_err(ServiceError::Internal)?;
        let truncated_envelope_bytes =
            library_envelope_bytes(true).map_err(ServiceError::Internal)?;
        let mut total_bytes = envelope_bytes;
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok((position, mut group)) => {
                    let separator = usize::from(!collected.is_empty());
                    let remaining_items = MAX_AGGREGATE_LIBRARY_ITEMS.saturating_sub(total_items);
                    let remaining_bytes = MAX_AGGREGATE_LIBRARY_BYTES.saturating_sub(total_bytes);
                    match fit_group_to_budget(
                        &mut group,
                        remaining_items,
                        remaining_bytes,
                        separator,
                    ) {
                        Ok(Some(used_bytes)) => {
                            let group_bytes = used_bytes.saturating_sub(separator);
                            total_items += group.items.len();
                            total_group_bytes = total_group_bytes.saturating_add(group_bytes);
                            total_bytes = total_bytes.saturating_add(used_bytes);
                            collected.push((position, group, group_bytes));
                        }
                        Ok(None) => {
                            groups_truncated = true;
                        }
                        Err(error) => {
                            group.items.clear();
                            group.truncated = false;
                            group.error = Some(error);
                            match group_metadata_bytes(&group, group.truncated) {
                                Ok(metadata) => {
                                    let fallback = metadata.saturating_add(separator);
                                    if fallback <= remaining_bytes {
                                        total_group_bytes =
                                            total_group_bytes.saturating_add(metadata);
                                        total_bytes = total_bytes.saturating_add(fallback);
                                        collected.push((position, group, metadata));
                                    } else {
                                        groups_truncated = true;
                                    }
                                }
                                Err(_) => groups_truncated = true,
                            }
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "a library task failed");
                }
            }
        }
        collected.sort_by_key(|(position, _, _)| *position);
        if groups_truncated {
            trim_groups_for_truncated_envelope(
                &mut collected,
                &mut total_group_bytes,
                truncated_envelope_bytes,
                MAX_AGGREGATE_LIBRARY_BYTES,
            );
        }

        Ok((
            LibraryResponse {
                groups: collected.into_iter().map(|(_, group, _)| group).collect(),
                groups_truncated,
            },
            admission,
        ))
    }

    pub async fn library_detail(
        &self,
        service_id: i64,
        remote_id: i64,
    ) -> Result<(LibraryDetail, tokio::sync::OwnedSemaphorePermit), ServiceError> {
        validate_library_item_ids(service_id, remote_id)?;
        let service = self.get(service_id).await?;
        validate_library_service(&service)?;
        let admission = self
            .library_requests
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                ServiceError::TooManyRequests("library service is busy; try again".to_string())
            })?;
        let _slot = self.acquire_library_slot().await?;
        let current = self.reload_library_service(&service).await?;
        let resource = client::fetch_library_item(
            &self.client,
            &current.base_url,
            &current.api_key,
            &current.kind,
            remote_id,
        )
        .await
        .map_err(|error| map_library_item_error(error, "fetch library item"))?;
        let detail = normalize_library_detail(&current, remote_id, &resource)
            .map_err(ServiceError::BadGateway)?;
        Ok((detail, admission))
    }

    pub async fn update_library_item(
        &self,
        service_id: i64,
        remote_id: i64,
        input: LibraryItemUpdate,
    ) -> Result<(LibraryDetail, tokio::sync::OwnedSemaphorePermit), ServiceError> {
        let mut errors = Vec::new();
        if service_id <= 0 {
            errors.push(
                ValidationError::new("serviceId", "Service id must be positive")
                    .with_attempted(service_id),
            );
        }
        if remote_id <= 0 {
            errors.push(
                ValidationError::new("remoteId", "Remote id must be positive")
                    .with_attempted(remote_id),
            );
        }
        let version = match input.version {
            Some(value) if value > 0 => Some(value),
            Some(value) => {
                errors.push(
                    ValidationError::new("version", "Version must be positive")
                        .with_attempted(value),
                );
                None
            }
            None => {
                errors.push(ValidationError::new("version", "Version is required"));
                None
            }
        };
        if input.monitored.is_none() {
            errors.push(ValidationError::new("monitored", "Monitored is required"));
        }
        if !errors.is_empty() {
            return Err(ServiceError::Validation(errors));
        }
        let version = version.unwrap_or_default();
        let monitored = input.monitored.unwrap_or_default();
        let service = self.get(service_id).await?;
        validate_library_service(&service)?;
        if version != service.version {
            return Err(ServiceError::Conflict(
                "service was changed; reload the library item and try again".to_string(),
            ));
        }
        let admission = self
            .library_requests
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                ServiceError::TooManyRequests("library service is busy; try again".to_string())
            })?;
        let _slot = self.acquire_library_slot().await?;
        let current = self.reload_library_service(&service).await?;
        let (resource, etag) = client::fetch_library_item_for_update(
            &self.client,
            &current.base_url,
            &current.api_key,
            &current.kind,
            remote_id,
        )
        .await
        .map_err(|error| map_library_item_error(error, "fetch library item"))?;
        let resource = client::prepare_library_item_update(resource, remote_id, monitored)
            .map_err(|error| map_library_item_error(error, "prepare library update"))?;
        let write_gate = self.service_write_gate(service_id);
        let _write_gate = write_gate.lock().await;
        let current = self.reload_library_service(&service).await?;
        let resource = client::put_library_item(
            &self.client,
            &current.base_url,
            &current.api_key,
            &current.kind,
            remote_id,
            &resource,
            etag.as_deref(),
        )
        .await
        .map_err(|error| map_library_item_error(error, "update library item"))?;
        let detail = normalize_library_detail(&current, remote_id, &resource)
            .map_err(ServiceError::BadGateway)?;
        if detail.monitored != Some(monitored) {
            return Err(ServiceError::BadGateway(
                "service did not confirm the requested monitored state".to_string(),
            ));
        }
        Ok((detail, admission))
    }

    fn service_write_gate(&self, service_id: i64) -> Arc<tokio::sync::Mutex<()>> {
        let mut gates = self
            .service_write_gates
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        gates.retain(|_, gate| gate.strong_count() > 0);
        if let Some(gate) = gates.get(&service_id).and_then(Weak::upgrade) {
            gate
        } else {
            let gate = Arc::new(tokio::sync::Mutex::new(()));
            gates.insert(service_id, Arc::downgrade(&gate));
            gate
        }
    }

    async fn acquire_library_slot(
        &self,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, ServiceError> {
        match tokio::time::timeout(SLOT_WAIT, self.library_slots.clone().acquire_owned()).await {
            Ok(Ok(permit)) => Ok(permit),
            Ok(Err(_)) => Err(ServiceError::BadGateway(
                "library service limiter was closed".to_string(),
            )),
            Err(_) => Err(ServiceError::TooManyRequests(
                "library service is busy; try again".to_string(),
            )),
        }
    }

    async fn reload_library_service(
        &self,
        snapshot: &ManagedService,
    ) -> Result<ManagedService, ServiceError> {
        match self.repository.get(snapshot.id).await? {
            Some(current)
                if current.enable
                    && LIBRARY_KINDS.contains(&current.kind.as_str())
                    && current.kind == snapshot.kind
                    && current.version == snapshot.version =>
            {
                Ok(current)
            }
            Some(_) => Err(ServiceError::Conflict(
                "service was changed before the request was sent; reload and try again".to_string(),
            )),
            None => Err(ServiceError::NotFound(format!(
                "service {} was not found",
                snapshot.id
            ))),
        }
    }

    pub async fn search(
        &self,
        query: Option<&str>,
        limit: Option<u32>,
    ) -> Result<Vec<UnifiedSearchResult>, ServiceError> {
        let query = query.unwrap_or_default().trim();
        let mut errors = Vec::new();
        if query.is_empty() {
            errors.push(ValidationError::new("query", "Search query is required"));
        } else if query.chars().count() > 200 {
            errors.push(ValidationError::new(
                "query",
                "Search query must be at most 200 characters",
            ));
        }
        let limit = limit.unwrap_or(50);
        if !(1..=1000).contains(&limit) {
            errors.push(ValidationError::new(
                "limit",
                "Limit must be between 1 and 1000",
            ));
        }
        if !errors.is_empty() {
            return Err(ServiceError::Validation(errors));
        }

        let matching: Vec<ManagedService> = self
            .repository
            .list()
            .await?
            .into_iter()
            .filter(|service| service.enable && service.kind == "prowlarr")
            .collect();
        if matching.is_empty() {
            return Ok(Vec::new());
        }

        let mut tasks = tokio::task::JoinSet::new();
        for service in matching {
            let slots = self.slots.clone();
            let repository = self.repository.clone();
            let client = self.client.clone();
            let query = query.to_string();
            tasks.spawn(async move {
                let result = async {
                    let _permit = match tokio::time::timeout(SLOT_WAIT, slots.acquire_owned()).await
                    {
                        Ok(Ok(permit)) => permit,
                        Ok(Err(_)) => return Err("service limiter was closed".to_string()),
                        Err(_) => return Err("timed out waiting for a service slot".to_string()),
                    };
                    match repository.get(service.id).await {
                        Ok(Some(current))
                            if current.enable
                                && current.kind == "prowlarr"
                                && current.version == service.version => {}
                        Ok(_) => {
                            return Err("service changed before the request was sent".to_string());
                        }
                        Err(_) => return Err("could not reload service settings".to_string()),
                    }
                    client::search_prowlarr(
                        &client,
                        &service.base_url,
                        &service.api_key,
                        &query,
                        limit,
                    )
                    .await
                }
                .await;
                (service.id, service.name, result)
            });
        }

        let mut successes = 0usize;
        let mut results = Vec::new();
        let mut failures = Vec::new();
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok((service_id, service_name, Ok(releases))) => {
                    successes += 1;
                    for release in releases {
                        if results.len() >= MAX_AGGREGATE_RESULTS {
                            tasks.abort_all();
                            break;
                        }
                        results.push(UnifiedSearchResult {
                            service_id,
                            service_name: service_name.clone(),
                            release,
                        });
                    }
                    if results.len() >= MAX_AGGREGATE_RESULTS {
                        tasks.abort_all();
                        break;
                    }
                }
                Ok((_, name, Err(error))) => {
                    tracing::warn!(service = %name, %error, "remote service search failed");
                    failures.push(format!("{name}: {error}"));
                }
                Err(error) => {
                    tracing::warn!(%error, "a service search task failed");
                    failures.push("a service search task failed".to_string());
                }
            }
        }

        if successes == 0 && !failures.is_empty() {
            return Err(ServiceError::BadGateway(format!(
                "search failed: {}",
                failures.join("; ")
            )));
        }

        Ok(results)
    }

    pub async fn sync_prowlarr_applications(
        &self,
        force_sync: bool,
    ) -> Result<Vec<ProwlarrSyncResult>, ServiceError> {
        let matching: Vec<ManagedService> = self
            .repository
            .list()
            .await?
            .into_iter()
            .filter(|service| service.enable && service.kind == "prowlarr")
            .collect();
        if matching.is_empty() {
            return Ok(Vec::new());
        }

        let mut metadata = Vec::with_capacity(matching.len());
        let mut tasks = tokio::task::JoinSet::new();
        for (position, service) in matching.into_iter().enumerate() {
            metadata.push((service.id, service.name.clone()));
            let slots = self.slots.clone();
            let repository = self.repository.clone();
            let client = self.client.clone();
            tasks.spawn(async move {
                let result = async {
                    let _permit = match tokio::time::timeout(SLOT_WAIT, slots.acquire_owned()).await
                    {
                        Ok(Ok(permit)) => permit,
                        Ok(Err(_)) => return Err("service limiter was closed".to_string()),
                        Err(_) => return Err("timed out waiting for a service slot".to_string()),
                    };
                    match repository.get(service.id).await {
                        Ok(Some(current))
                            if current.enable
                                && current.kind == "prowlarr"
                                && current.version == service.version => {}
                        Ok(_) => {
                            return Err("service changed before the request was sent".to_string());
                        }
                        Err(_) => return Err("could not reload service settings".to_string()),
                    }
                    client::sync_prowlarr_applications(
                        &client,
                        &service.base_url,
                        &service.api_key,
                        force_sync,
                    )
                    .await
                }
                .await;
                let entry = match result {
                    Ok(result) => ProwlarrSyncResult {
                        service_id: service.id,
                        service_name: service.name,
                        result: Some(result),
                        error: None,
                    },
                    Err(error) => {
                        tracing::warn!(
                            service = %service.name,
                            %error,
                            "prowlarr application sync failed"
                        );
                        ProwlarrSyncResult {
                            service_id: service.id,
                            service_name: service.name,
                            result: None,
                            error: Some(error),
                        }
                    }
                };
                (position, entry)
            });
        }

        let mut collected = Vec::new();
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok(entry) => collected.push(entry),
                Err(error) => {
                    tracing::warn!(%error, "a prowlarr sync task failed");
                }
            }
        }
        if collected.len() < metadata.len() {
            let mut seen = vec![false; metadata.len()];
            for (position, _) in &collected {
                if let Some(flag) = seen.get_mut(*position) {
                    *flag = true;
                }
            }
            for (position, (service_id, service_name)) in metadata.into_iter().enumerate() {
                if !seen[position] {
                    collected.push((
                        position,
                        ProwlarrSyncResult {
                            service_id,
                            service_name,
                            result: None,
                            error: Some("service sync task failed".to_string()),
                        },
                    ));
                }
            }
        }
        collected.sort_by_key(|(position, _)| *position);

        Ok(collected.into_iter().map(|(_, entry)| entry).collect())
    }
}

fn collect_library_items(
    service: &ManagedService,
    resources: Vec<serde_json::Value>,
    query: Option<&str>,
) -> Result<(Vec<LibraryItem>, bool), String> {
    let query = query.map(str::to_lowercase);
    let mut items = Vec::new();
    let mut retained_bytes = 2usize;
    let mut truncated = false;
    for resource in resources {
        if let Some(query) = query.as_ref() {
            let Some(title) = raw_library_title(service, &resource) else {
                continue;
            };
            if !title.to_lowercase().contains(query) {
                continue;
            }
        }
        if items.len() >= MAX_LIBRARY_ITEMS || retained_bytes >= MAX_LIBRARY_BYTES_PER_SERVICE {
            truncated = true;
            break;
        }
        let item = normalize_library_item(service, resource)?;
        let item_bytes = library_item_bytes(&item)?;
        let framing = usize::from(!items.is_empty());
        let needed = retained_bytes
            .saturating_add(framing)
            .saturating_add(item_bytes);
        if needed <= MAX_LIBRARY_BYTES_PER_SERVICE {
            retained_bytes = needed;
            items.push(item);
        } else {
            truncated = true;
            break;
        }
    }
    Ok((items, truncated))
}

fn library_item_bytes(item: &LibraryItem) -> Result<usize, String> {
    serde_json::to_vec(item)
        .map(|bytes| bytes.len())
        .map_err(|_| "could not serialize library response".to_string())
}

fn group_metadata_bytes(group: &LibraryGroup, truncated: bool) -> Result<usize, String> {
    let probe = LibraryGroup {
        service_id: group.service_id,
        service_name: group.service_name.clone(),
        kind: group.kind.clone(),
        items: Vec::new(),
        truncated,
        error: group.error.clone(),
    };
    serde_json::to_vec(&probe)
        .map(|bytes| bytes.len())
        .map_err(|_| "could not serialize library response".to_string())
}

fn library_envelope_bytes(truncated: bool) -> Result<usize, anyhow::Error> {
    serde_json::to_vec(&LibraryResponse {
        groups: Vec::new(),
        groups_truncated: truncated,
    })
    .map(|bytes| bytes.len())
    .map_err(anyhow::Error::new)
}

fn trim_groups_for_truncated_envelope(
    collected: &mut Vec<(usize, LibraryGroup, usize)>,
    total_group_bytes: &mut usize,
    envelope_bytes: usize,
    max_bytes: usize,
) {
    while !collected.is_empty()
        && envelope_bytes
            .saturating_add(*total_group_bytes)
            .saturating_add(collected.len().saturating_sub(1))
            > max_bytes
    {
        if let Some((_, _, group_bytes)) = collected.pop() {
            *total_group_bytes = (*total_group_bytes).saturating_sub(group_bytes);
        }
    }
}

fn fit_group_to_budget(
    group: &mut LibraryGroup,
    remaining_items: usize,
    remaining_total_bytes: usize,
    separator: usize,
) -> Result<Option<usize>, String> {
    let complete_bytes = serde_json::to_vec(group)
        .map(|bytes| bytes.len())
        .map_err(|_| "could not serialize library response".to_string())?;
    let complete_total = complete_bytes.saturating_add(separator);
    if group.items.len() <= remaining_items && complete_total <= remaining_total_bytes {
        return Ok(Some(complete_total));
    }

    let reserved = group_metadata_bytes(group, true)?.saturating_add(separator);
    if reserved > remaining_total_bytes {
        return Ok(None);
    }
    let item_budget = remaining_total_bytes - reserved;
    let mut kept_items = 0usize;
    let mut kept_bytes = 0usize;
    for item in &group.items {
        if kept_items >= remaining_items {
            break;
        }
        let item_bytes = library_item_bytes(item)?;
        let framing = usize::from(kept_items > 0);
        let needed = kept_bytes
            .saturating_add(framing)
            .saturating_add(item_bytes);
        if needed > item_budget {
            break;
        }
        kept_bytes = needed;
        kept_items += 1;
    }
    if kept_items < group.items.len() {
        group.items.truncate(kept_items);
        group.truncated = true;
    }
    Ok(Some(reserved.saturating_add(kept_bytes)))
}

fn raw_library_title<'a>(
    service: &ManagedService,
    resource: &'a serde_json::Value,
) -> Option<&'a str> {
    match service.kind.as_str() {
        "radarr" | "sonarr" => resource.get("title"),
        "lidarr" => resource.get("artistName"),
        "readarr" => resource.get("authorName").or_else(|| resource.get("name")),
        _ => None,
    }
    .and_then(serde_json::Value::as_str)
}

fn validate_library_item_ids(service_id: i64, remote_id: i64) -> Result<(), ServiceError> {
    let mut errors = Vec::new();
    if service_id <= 0 {
        errors.push(
            ValidationError::new("serviceId", "Service id must be positive")
                .with_attempted(service_id),
        );
    }
    if remote_id <= 0 {
        errors.push(
            ValidationError::new("remoteId", "Remote id must be positive")
                .with_attempted(remote_id),
        );
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(ServiceError::Validation(errors))
    }
}

fn validate_library_service(service: &ManagedService) -> Result<(), ServiceError> {
    let mut errors = Vec::new();
    if !service.enable {
        errors.push(ValidationError::new("serviceId", "Service is disabled"));
    }
    if !LIBRARY_KINDS.contains(&service.kind.as_str()) {
        errors.push(ValidationError::new(
            "serviceId",
            "Service kind does not support library items",
        ));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(ServiceError::Validation(errors))
    }
}

fn map_library_item_error(error: client::LibraryItemError, action: &str) -> ServiceError {
    match error {
        client::LibraryItemError::NotFound => {
            ServiceError::NotFound("library item was not found on the service".to_string())
        }
        client::LibraryItemError::Conflict => ServiceError::Conflict(
            "library item was changed on the service; reload and try again".to_string(),
        ),
        client::LibraryItemError::Other(message) => {
            ServiceError::BadGateway(format!("could not {action}: {message}"))
        }
    }
}

fn normalize_library_detail(
    service: &ManagedService,
    requested_remote_id: i64,
    resource: &serde_json::Value,
) -> Result<LibraryDetail, String> {
    let remote_id = resource
        .get("id")
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| "service returned invalid library response".to_string())?;
    if remote_id != requested_remote_id {
        return Err("service returned an unexpected library item".to_string());
    }
    let title = raw_library_title(service, resource)
        .ok_or_else(|| "service returned invalid library response".to_string())?
        .to_string();
    let year = resource
        .get("year")
        .and_then(serde_json::Value::as_i64)
        .and_then(|value| i32::try_from(value).ok());
    let monitored = resource
        .get("monitored")
        .and_then(serde_json::Value::as_bool);
    let path = resource
        .get("path")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let overview = resource
        .get("overview")
        .or_else(|| resource.get("description"))
        .or_else(|| resource.get("biography"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let status = resource
        .get("status")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);

    Ok(LibraryDetail {
        service_id: service.id,
        service_version: service.version,
        service_name: service.name.clone(),
        kind: service.kind.clone(),
        remote_id,
        title,
        year,
        monitored,
        path,
        overview,
        status,
    })
}

fn normalize_library_item(
    service: &ManagedService,
    resource: serde_json::Value,
) -> Result<LibraryItem, String> {
    let remote_id = resource
        .get("id")
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| "service returned invalid library response".to_string())?;
    let title = raw_library_title(service, &resource)
        .ok_or_else(|| "service returned invalid library response".to_string())?
        .to_string();
    let year = resource
        .get("year")
        .and_then(serde_json::Value::as_i64)
        .and_then(|value| i32::try_from(value).ok());
    let monitored = resource
        .get("monitored")
        .and_then(serde_json::Value::as_bool);
    let path = resource
        .get("path")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);

    Ok(LibraryItem {
        service_id: service.id,
        service_name: service.name.clone(),
        kind: service.kind.clone(),
        remote_id,
        title,
        year,
        monitored,
        path,
    })
}

async fn load_and_fetch_status(
    slots: &Arc<tokio::sync::Semaphore>,
    repository: &Arc<dyn ServiceRepository>,
    client: &reqwest::Client,
    service: &ManagedService,
) -> Result<crate::models::RemoteStatus, String> {
    let _permit = match tokio::time::timeout(SLOT_WAIT, slots.clone().acquire_owned()).await {
        Ok(Ok(permit)) => permit,
        Ok(Err(_)) => return Err("service limiter was closed".to_string()),
        Err(_) => return Err("timed out waiting for a service slot".to_string()),
    };
    match repository.get(service.id).await {
        Ok(Some(current)) if current.enable && current.version == service.version => {}
        Ok(_) => return Err("service changed before the request was sent".to_string()),
        Err(_) => return Err("could not reload service settings".to_string()),
    }
    client::fetch_status(client, &service.base_url, &service.api_key, &service.kind).await
}

fn duplicate_name_error(name: String) -> ServiceError {
    ServiceError::Validation(vec![
        ValidationError::new("name", "A service with this name already exists")
            .with_attempted(name),
    ])
}

fn validate_create(input: ServiceInput) -> Result<ServiceFields, ServiceError> {
    let mut errors = Vec::new();
    let name = input.name.unwrap_or_default();
    let name = name.trim();
    if name.is_empty() {
        errors.push(ValidationError::new("name", "Name is required"));
    } else if name.chars().count() > 100 {
        errors.push(ValidationError::new(
            "name",
            "Name must be at most 100 characters",
        ));
    }

    let raw_kind = input.kind.unwrap_or_default();
    let kind = SERVICE_KINDS
        .iter()
        .find(|candidate| candidate.eq_ignore_ascii_case(raw_kind.trim()))
        .map(|value| (*value).to_string());
    if kind.is_none() {
        errors.push(
            ValidationError::new(
                "kind",
                format!("Kind must be one of {}", SERVICE_KINDS.join(", ")),
            )
            .with_attempted(raw_kind.trim()),
        );
    }

    let raw_base_url = input.base_url.unwrap_or_default();
    let base_url = match client::normalize_base_url(&raw_base_url) {
        Ok(value) => Some(value),
        Err(_) => {
            errors.push(
                ValidationError::new(
                    "baseUrl",
                    "BaseUrl must be an http(s) URL without credentials, query or fragment",
                )
                .with_attempted(raw_base_url.trim()),
            );
            None
        }
    };

    let raw_api_key = input.api_key.unwrap_or_default();
    let api_key = raw_api_key.trim();
    if api_key.is_empty() {
        errors.push(ValidationError::new("apiKey", "ApiKey is required"));
    } else if api_key.len() > 4096 {
        errors.push(ValidationError::new(
            "apiKey",
            "ApiKey must be at most 4096 bytes",
        ));
    }

    let priority = input.priority.unwrap_or(0);
    if !(-10_000..=10_000).contains(&priority) {
        errors.push(
            ValidationError::new("priority", "Priority must be between -10000 and 10000")
                .with_attempted(priority),
        );
    }

    if !errors.is_empty() {
        return Err(ServiceError::Validation(errors));
    }

    Ok(ServiceFields {
        name: name.to_string(),
        kind: kind.unwrap_or_default(),
        base_url: base_url.unwrap_or_default(),
        api_key: api_key.to_string(),
        enable: input.enable.unwrap_or(true),
        priority,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_service_inputs() {
        let valid = validate_create(ServiceInput {
            id: None,
            version: None,
            name: Some(" Radarr ".to_string()),
            kind: Some("Radarr".to_string()),
            base_url: Some("http://localhost:7878/".to_string()),
            api_key: Some(" secret ".to_string()),
            enable: None,
            priority: Some(5),
        })
        .unwrap();
        assert_eq!(valid.name, "Radarr");
        assert_eq!(valid.kind, "radarr");
        assert_eq!(valid.base_url, "http://localhost:7878");
        assert_eq!(valid.api_key, "secret");
        assert!(valid.enable);
        assert_eq!(valid.priority, 5);

        let invalid = validate_create(ServiceInput {
            id: None,
            version: None,
            name: Some(" ".to_string()),
            kind: Some("unknown".to_string()),
            base_url: Some("http://user:pass@example.test".to_string()),
            api_key: Some(" ".to_string()),
            enable: None,
            priority: Some(20_000),
        });
        let Err(ServiceError::Validation(errors)) = invalid else {
            panic!("expected validation errors");
        };
        for property in ["name", "kind", "baseUrl", "apiKey", "priority"] {
            assert!(
                errors.iter().any(|error| error.property_name == property),
                "missing error for {property}"
            );
        }
    }

    fn test_service() -> ManagedService {
        ManagedService {
            id: 1,
            version: 1,
            name: "Radarr".to_string(),
            kind: "radarr".to_string(),
            base_url: "http://localhost:7878".to_string(),
            api_key: "secret".to_string(),
            enable: true,
            priority: 0,
            added: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn library_detail_uses_biography_for_readarr_authors() {
        let mut service = test_service();
        service.kind = "readarr".to_string();
        let detail = normalize_library_detail(
            &service,
            7,
            &serde_json::json!({
                "id": 7,
                "authorName": "Frank Herbert",
                "monitored": true,
                "biography": "American science-fiction author."
            }),
        )
        .unwrap();
        assert_eq!(detail.title, "Frank Herbert");
        assert_eq!(
            detail.overview.as_deref(),
            Some("American science-fiction author.")
        );
    }

    #[test]
    fn library_filter_runs_before_item_cap_and_records_truncation() {
        let service = test_service();
        let mut resources: Vec<serde_json::Value> = (0..MAX_LIBRARY_ITEMS)
            .map(|index| serde_json::json!({"id": index + 1, "title": format!("Movie {index}")}))
            .collect();
        resources.push(serde_json::json!({"title": "Other"}));
        resources.push(serde_json::json!({"id": 6000, "title": "Target Movie"}));
        resources.push(serde_json::json!({"id": 7000}));

        let (filtered, truncated) =
            collect_library_items(&service, resources.clone(), Some("target")).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].title, "Target Movie");
        assert!(!truncated);

        let (all, truncated) = collect_library_items(&service, resources, None).unwrap();
        assert_eq!(all.len(), MAX_LIBRARY_ITEMS);
        assert!(truncated);

        let mut matching_cap: Vec<serde_json::Value> = (0..MAX_LIBRARY_ITEMS)
            .map(|index| serde_json::json!({"id": index + 1, "title": format!("Match {index}")}))
            .collect();
        matching_cap.push(serde_json::json!({"id": 9000, "title": "Other"}));
        let (matched, truncated) =
            collect_library_items(&service, matching_cap, Some("match")).unwrap();
        assert_eq!(matched.len(), MAX_LIBRARY_ITEMS);
        assert!(!truncated);
    }

    #[test]
    fn library_byte_cap_truncates_large_groups() {
        let service = test_service();
        let big_title = "x".repeat(600_000);
        let resources = vec![
            serde_json::json!({"id": 1, "title": big_title}),
            serde_json::json!({"id": 2, "title": "y".repeat(600_000)}),
        ];
        let (items, truncated) = collect_library_items(&service, resources, None).unwrap();
        assert_eq!(items.len(), 1);
        assert!(truncated);
    }

    #[test]
    fn library_byte_cap_includes_array_framing() {
        let service = test_service();
        let base =
            normalize_library_item(&service, serde_json::json!({"id": 1, "title": "x"})).unwrap();
        let base_bytes = library_item_bytes(&base).unwrap();
        let title_len = MAX_LIBRARY_BYTES_PER_SERVICE - base_bytes;
        let resources = vec![serde_json::json!({"id": 1, "title": "x".repeat(title_len)})];
        let (items, truncated) = collect_library_items(&service, resources, None).unwrap();
        assert!(items.is_empty());
        assert!(truncated);
    }

    #[test]
    fn aggregate_caps_trim_groups_by_count_and_bytes() {
        let service = test_service();
        let (items, _) = collect_library_items(
            &service,
            vec![
                serde_json::json!({"id": 1, "title": "One"}),
                serde_json::json!({"id": 2, "title": "Two"}),
            ],
            None,
        )
        .unwrap();
        let mut group = LibraryGroup {
            service_id: 1,
            service_name: "Radarr".to_string(),
            kind: "radarr".to_string(),
            items,
            truncated: false,
            error: None,
        };
        let used = fit_group_to_budget(&mut group, 1, MAX_AGGREGATE_LIBRARY_BYTES, 0)
            .unwrap()
            .unwrap();
        assert_eq!(group.items.len(), 1);
        assert!(group.truncated);
        assert!(used > 0);

        let mut byte_limited = LibraryGroup {
            service_id: 2,
            service_name: "Sonarr".to_string(),
            kind: "sonarr".to_string(),
            items: group.items.clone(),
            truncated: false,
            error: None,
        };
        let fitted = fit_group_to_budget(&mut byte_limited, 10, 0, 1).unwrap();
        assert!(fitted.is_none());
        assert_eq!(byte_limited.items.len(), 1);
        assert!(!byte_limited.truncated);

        let mut empty = LibraryGroup {
            service_id: 3,
            service_name: "Lidarr".to_string(),
            kind: "lidarr".to_string(),
            items: Vec::new(),
            truncated: false,
            error: Some("service returned HTTP 401".to_string()),
        };
        assert!(fit_group_to_budget(&mut empty, 0, 0, 1).unwrap().is_none());
        assert!(!empty.truncated);
        assert_eq!(empty.error.as_deref(), Some("service returned HTTP 401"));
    }

    #[test]
    fn group_metadata_must_fit_remaining_budget_and_envelope_is_reserved() {
        let group = LibraryGroup {
            service_id: 1,
            service_name: "Radarr".to_string(),
            kind: "radarr".to_string(),
            items: Vec::new(),
            truncated: false,
            error: Some("service returned HTTP 401".to_string()),
        };
        let metadata = group_metadata_bytes(&group, false).unwrap();
        let truncated_metadata = group_metadata_bytes(&group, true).unwrap();
        assert!(truncated_metadata > metadata);
        let mut too_tight = group.clone();
        assert!(
            fit_group_to_budget(&mut too_tight, 10, metadata - 1, 0)
                .unwrap()
                .is_none()
        );
        let mut exact = group.clone();
        let used = fit_group_to_budget(&mut exact, 10, metadata, 0)
            .unwrap()
            .unwrap();
        assert_eq!(used, metadata);
        assert!(!exact.truncated);
        assert_eq!(exact.error.as_deref(), Some("service returned HTTP 401"));

        let mut item_group = group.clone();
        item_group.items.push(
            normalize_library_item(
                &test_service(),
                serde_json::json!({"id": 1, "title": "One"}),
            )
            .unwrap(),
        );
        let mut cannot_trim = item_group.clone();
        assert!(
            fit_group_to_budget(&mut cannot_trim, 10, metadata, 0)
                .unwrap()
                .is_none()
        );
        assert_eq!(cannot_trim.items.len(), 1);
        assert!(!cannot_trim.truncated);

        let envelope_false = library_envelope_bytes(false).unwrap();
        let envelope_true = library_envelope_bytes(true).unwrap();
        assert!(envelope_true > envelope_false);
        let empty = serde_json::to_vec(&LibraryResponse {
            groups: Vec::new(),
            groups_truncated: false,
        })
        .unwrap();
        assert_eq!(envelope_false, empty.len());
        let truncated = LibraryResponse {
            groups: Vec::new(),
            groups_truncated: true,
        };
        assert_eq!(serde_json::to_vec(&truncated).unwrap().len(), envelope_true);

        let make_group = |id: i64| LibraryGroup {
            service_id: id,
            service_name: format!("Service {id}"),
            kind: "radarr".to_string(),
            items: Vec::new(),
            truncated: false,
            error: None,
        };
        let group_a = make_group(1);
        let bytes_a = serde_json::to_vec(&group_a).unwrap().len();
        let group_b = make_group(2);
        let bytes_b = serde_json::to_vec(&group_b).unwrap().len();

        // One group fits exactly without the groupsTruncated flag.
        let without_flag = LibraryResponse {
            groups: vec![group_a.clone()],
            groups_truncated: false,
        };
        assert_eq!(
            serde_json::to_vec(&without_flag).unwrap().len(),
            envelope_false + bytes_a
        );

        // The same group fits exactly when the flag is emitted.
        let mut exact_with_flag = vec![(0usize, group_a.clone(), bytes_a)];
        let mut flag_total = bytes_a;
        trim_groups_for_truncated_envelope(
            &mut exact_with_flag,
            &mut flag_total,
            envelope_true,
            envelope_true + bytes_a,
        );
        assert_eq!(exact_with_flag.len(), 1);

        // Two groups fit without the flag but the second is removed to make room for it.
        let mut needs_flag = vec![(0usize, group_a, bytes_a), (1usize, group_b, bytes_b)];
        let mut needs_total = bytes_a + bytes_b;
        trim_groups_for_truncated_envelope(
            &mut needs_flag,
            &mut needs_total,
            envelope_true,
            envelope_false + bytes_a + 1 + bytes_b,
        );
        assert_eq!(needs_flag.len(), 1);
        assert_eq!(needs_total, bytes_a);
    }
}
