use std::sync::Arc;

use super::{ServiceError, ValidationError, now_rfc3339};
use crate::models::{MediaRequest, RequestQueue};
use crate::repositories::{RepositoryError, RequestFields, RequestRepository, ServiceRepository};

const REQUEST_KINDS: &[&str] = &["radarr", "sonarr", "lidarr", "readarr"];
const REQUEST_STATUSES: &[&str] = &["wanted", "requested", "available"];
const MAX_TITLE_CHARS: usize = 200;
const MAX_NOTE_CHARS: usize = 500;
const MIN_YEAR: i32 = 1800;
const MAX_YEAR: i32 = 3000;

#[derive(Debug, Clone, Default)]
pub struct RequestInput {
    pub history_id: Option<String>,
    pub version: Option<i64>,
    pub kind: Option<String>,
    pub title: Option<String>,
    pub year: Option<i32>,
    pub service_id: Option<i64>,
    pub remote_id: Option<i64>,
    pub status: Option<String>,
    pub note: Option<String>,
}

pub struct RequestService {
    repository: Arc<dyn RequestRepository>,
    services: Arc<dyn ServiceRepository>,
}

impl RequestService {
    pub fn new(
        repository: Arc<dyn RequestRepository>,
        services: Arc<dyn ServiceRepository>,
    ) -> Self {
        Self {
            repository,
            services,
        }
    }

    pub async fn list(&self, session_id: Option<i64>) -> Result<RequestQueue, ServiceError> {
        let history_id = self.repository.history_id().await?;
        let requests = self.repository.list().await?;
        Ok(RequestQueue {
            history_id,
            session_id,
            requests,
        })
    }

    pub async fn get(&self, id: i64) -> Result<MediaRequest, ServiceError> {
        self.repository
            .get(id)
            .await?
            .ok_or_else(|| ServiceError::NotFound(format!("request {id} was not found")))
    }

    pub async fn create(&self, input: RequestInput) -> Result<MediaRequest, ServiceError> {
        let history_id = input.history_id.clone();
        let fields = validate_input(input, None)?;
        self.ensure_history(history_id.as_deref()).await?;
        self.validate_service_link(&fields).await?;
        match self.repository.create(fields, &now_rfc3339()).await {
            Ok(request) => Ok(request),
            Err(RepositoryError::Conflict) => Err(duplicate_request_error()),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn update(&self, id: i64, input: RequestInput) -> Result<MediaRequest, ServiceError> {
        let history_id = input.history_id.clone();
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
                    "request was changed by another request; reload and try again".to_string(),
                ));
            }
        }
        let fields = validate_input(input, Some(existing.status))?;
        self.ensure_history(history_id.as_deref()).await?;
        self.validate_service_link(&fields).await?;
        match self
            .repository
            .update(id, fields, existing.version, &now_rfc3339())
            .await
        {
            Ok(Some(request)) => Ok(request),
            Ok(None) => {
                if self.repository.get(id).await?.is_some() {
                    Err(ServiceError::Conflict(
                        "request was changed by another request; reload and try again".to_string(),
                    ))
                } else {
                    Err(ServiceError::NotFound(format!(
                        "request {id} was not found"
                    )))
                }
            }
            Err(RepositoryError::Conflict) => Err(duplicate_request_error()),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn delete(
        &self,
        id: i64,
        expected_version: Option<i64>,
        history_id: Option<&str>,
    ) -> Result<(), ServiceError> {
        if let Some(expected_version) = expected_version
            && expected_version <= 0
        {
            return Err(ServiceError::Validation(vec![ValidationError::new(
                "version",
                "Version must be positive",
            )]));
        }
        self.ensure_history(history_id).await?;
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
                    "request was changed by another request; reload and try again".to_string(),
                ));
            }
            return Err(ServiceError::NotFound(format!(
                "request {id} was not found"
            )));
        }

        if self.repository.delete(id).await? {
            Ok(())
        } else {
            Err(ServiceError::NotFound(format!(
                "request {id} was not found"
            )))
        }
    }

    async fn ensure_history(&self, provided: Option<&str>) -> Result<(), ServiceError> {
        let provided = provided.map(str::trim).unwrap_or("");
        if provided.is_empty() {
            return Err(ServiceError::Validation(vec![ValidationError::new(
                "historyId",
                "History id is required; reload the request queue",
            )]));
        }
        let current = self.repository.history_id().await?;
        if provided != current {
            return Err(ServiceError::Conflict(
                "request database history changed; reload the request queue and try again"
                    .to_string(),
            ));
        }
        Ok(())
    }

    async fn validate_service_link(&self, fields: &RequestFields) -> Result<(), ServiceError> {
        let Some(service_id) = fields.service_id else {
            return Ok(());
        };
        let service = self.services.get(service_id).await?.ok_or_else(|| {
            ServiceError::Validation(vec![ValidationError::new(
                "serviceId",
                "Selected service was not found",
            )])
        })?;
        if service.kind != fields.kind {
            return Err(ServiceError::Validation(vec![ValidationError::new(
                "serviceId",
                "Selected service kind does not match the request kind",
            )]));
        }
        Ok(())
    }
}

fn duplicate_request_error() -> ServiceError {
    ServiceError::Conflict("a request for this title and year already exists".to_string())
}

fn validate_input(
    input: RequestInput,
    existing_status: Option<String>,
) -> Result<RequestFields, ServiceError> {
    let mut errors = Vec::new();

    let kind = input.kind.unwrap_or_default().trim().to_lowercase();
    if !REQUEST_KINDS.contains(&kind.as_str()) {
        errors.push(ValidationError::new(
            "kind",
            "Kind must be one of radarr, sonarr, lidarr, readarr",
        ));
    }

    let title = input.title.unwrap_or_default().trim().to_string();
    if title.is_empty() {
        errors.push(ValidationError::new("title", "Title is required"));
    } else if title.chars().count() > MAX_TITLE_CHARS {
        errors.push(ValidationError::new(
            "title",
            format!("Title must be at most {MAX_TITLE_CHARS} characters"),
        ));
    }

    if let Some(year) = input.year
        && !(MIN_YEAR..=MAX_YEAR).contains(&year)
    {
        errors.push(ValidationError::new(
            "year",
            format!("Year must be between {MIN_YEAR} and {MAX_YEAR}"),
        ));
    }

    if let Some(service_id) = input.service_id
        && service_id <= 0
    {
        errors.push(ValidationError::new(
            "serviceId",
            "Service id must be positive",
        ));
    }

    if let Some(remote_id) = input.remote_id
        && remote_id <= 0
    {
        errors.push(ValidationError::new(
            "remoteId",
            "Remote id must be positive",
        ));
    }

    let status = input
        .status
        .or(existing_status)
        .unwrap_or_else(|| "wanted".to_string())
        .trim()
        .to_lowercase();
    if !REQUEST_STATUSES.contains(&status.as_str()) {
        errors.push(ValidationError::new(
            "status",
            "Status must be one of wanted, requested, available",
        ));
    }

    let note = input
        .note
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    if let Some(note) = note.as_deref()
        && note.chars().count() > MAX_NOTE_CHARS
    {
        errors.push(ValidationError::new(
            "note",
            format!("Note must be at most {MAX_NOTE_CHARS} characters"),
        ));
    }

    if !errors.is_empty() {
        return Err(ServiceError::Validation(errors));
    }

    Ok(RequestFields {
        kind,
        title,
        year: input.year,
        service_id: input.service_id,
        remote_id: input.remote_id,
        status,
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_input() -> RequestInput {
        RequestInput {
            kind: Some("radarr".to_string()),
            title: Some("The Matrix".to_string()),
            ..RequestInput::default()
        }
    }

    #[test]
    fn validates_boundaries_and_defaults() {
        let fields = validate_input(base_input(), None).unwrap();
        assert_eq!(fields.kind, "radarr");
        assert_eq!(fields.title, "The Matrix");
        assert_eq!(fields.status, "wanted");
        assert!(fields.note.is_none());

        let mut max_year = base_input();
        max_year.year = Some(MAX_YEAR);
        assert_eq!(validate_input(max_year, None).unwrap().year, Some(MAX_YEAR));

        let mut too_old = base_input();
        too_old.year = Some(MIN_YEAR - 1);
        assert!(validate_input(too_old, None).is_err());

        let mut max_title = base_input();
        max_title.title = Some("x".repeat(MAX_TITLE_CHARS));
        assert!(validate_input(max_title, None).is_ok());

        let mut long_title = base_input();
        long_title.title = Some("x".repeat(MAX_TITLE_CHARS + 1));
        assert!(validate_input(long_title, None).is_err());

        let mut max_note = base_input();
        max_note.note = Some("n".repeat(MAX_NOTE_CHARS));
        assert!(validate_input(max_note, None).unwrap().note.is_some());

        let mut long_note = base_input();
        long_note.note = Some("n".repeat(MAX_NOTE_CHARS + 1));
        assert!(validate_input(long_note, None).is_err());

        let mut zero_service = base_input();
        zero_service.service_id = Some(0);
        assert!(validate_input(zero_service, None).is_err());
    }

    #[test]
    fn preserves_existing_status_when_update_omits_it() {
        let mut input = base_input();
        input.title = Some("  Updated  ".to_string());
        let fields = validate_input(input, Some("available".to_string())).unwrap();
        assert_eq!(fields.status, "available");
        assert_eq!(fields.title, "Updated");
    }
}
