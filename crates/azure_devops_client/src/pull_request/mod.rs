//! Dedicated REST adapter for Azure Repos pull requests.
//!
//! The port reflects the public pull-request contract: typed values, explicit
//! project and repository scope, one dispatch per mutation and bounded reads.
//! Endpoint DTOs stay private to this crate; the operations layer only sees
//! the values exported here.

mod http;
mod models;
mod profile;

pub use profile::PrApiVersion;

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Method;
use url::Url;

use http::{Dispatch, PrHttp};
use models::{ProjectRef, PullRequestRecord, RefRecord, RepositoryRecord};

/// Default operation budget: 30 seconds, shared by all requests of one call.
pub const DEFAULT_OPERATION_BUDGET: Duration = Duration::from_secs(30);

/// A personal access token that stays distinct from ordinary strings.
#[derive(Clone, Default)]
pub struct PersonalAccessToken(String);

impl PersonalAccessToken {
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl From<String> for PersonalAccessToken {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for PersonalAccessToken {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl fmt::Debug for PersonalAccessToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PersonalAccessToken([REDACTED])")
    }
}

/// Whether a failed write was stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrWriteOutcome {
    NotApplied,
    Unknown,
    Applied,
}

impl PrWriteOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotApplied => "not_applied",
            Self::Unknown => "unknown",
            Self::Applied => "applied",
        }
    }
}

/// The result of a confirmed write.
#[derive(Clone, Debug, PartialEq)]
pub enum PrMutation<T> {
    Applied(T),
    AppliedWithoutResult,
}

/// Limited classification of a client failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrClientErrorKind {
    InvalidArgument,
    ConfigurationError,
    UnsupportedApiVersion,
    UnsupportedOperation,
    NotFound,
    Unauthenticated,
    AccessDenied,
    Conflict,
    Throttled,
    Redirect,
    UpstreamRejected,
    UpstreamUnavailable,
    UnexpectedResponse,
    ResponseTooLarge,
    Timeout,
    Transport,
    DeadlineExceeded,
    WriteOutcomeUnknown,
}

impl PrClientErrorKind {
    pub fn reason(self) -> &'static str {
        match self {
            Self::InvalidArgument => "invalid_input",
            Self::ConfigurationError => "configuration_error",
            Self::UnsupportedApiVersion => "unsupported_api_version",
            Self::UnsupportedOperation => "unsupported_operation",
            Self::NotFound => "not_found",
            Self::Unauthenticated => "unauthenticated",
            Self::AccessDenied => "access_denied",
            Self::Conflict => "revision_conflict",
            Self::Throttled => "throttled",
            Self::Redirect => "upstream_rejected",
            Self::UpstreamRejected | Self::UnexpectedResponse => "upstream_rejected",
            Self::UpstreamUnavailable
            | Self::Timeout
            | Self::Transport
            | Self::DeadlineExceeded => "upstream_unavailable",
            Self::ResponseTooLarge => "response_too_large",
            Self::WriteOutcomeUnknown => "write_outcome_unknown",
        }
    }
}

/// A classified pull request client failure. The detail never contains an
/// upstream body, header, token or repository content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrClientError {
    kind: PrClientErrorKind,
    detail: String,
    status: Option<u16>,
    write_outcome: Option<PrWriteOutcome>,
    retry_after: Option<Duration>,
}

impl PrClientError {
    pub fn new(kind: PrClientErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            status: None,
            write_outcome: None,
            retry_after: None,
        }
    }

    pub fn with_status(kind: PrClientErrorKind, status: u16, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            status: Some(status),
            write_outcome: None,
            retry_after: None,
        }
    }

    pub fn write_unknown(context: &str, reason: &str) -> Self {
        Self {
            kind: PrClientErrorKind::WriteOutcomeUnknown,
            detail: format!("{context}: the change could not be confirmed ({reason})"),
            status: None,
            write_outcome: Some(PrWriteOutcome::Unknown),
            retry_after: None,
        }
    }

    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(PrClientErrorKind::NotFound, detail)
    }

    pub fn unsupported_operation(detail: impl Into<String>) -> Self {
        Self::new(PrClientErrorKind::UnsupportedOperation, detail)
    }

    pub fn invalid_argument(detail: impl Into<String>) -> Self {
        Self::new(PrClientErrorKind::InvalidArgument, detail)
    }

    pub fn with_write_outcome(mut self, outcome: Option<PrWriteOutcome>) -> Self {
        self.write_outcome = outcome;
        self
    }

    pub fn with_retry_after(mut self, retry_after: Option<Duration>) -> Self {
        self.retry_after = retry_after;
        self
    }

    pub fn kind(&self) -> PrClientErrorKind {
        self.kind
    }

    pub fn reason(&self) -> &'static str {
        self.kind.reason()
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }

    pub fn status(&self) -> Option<u16> {
        self.status
    }

    pub fn write_outcome(&self) -> Option<PrWriteOutcome> {
        self.write_outcome
    }

    pub fn retry_after(&self) -> Option<Duration> {
        self.retry_after
    }

    pub(crate) fn is_retryable(&self) -> bool {
        matches!(
            self.kind,
            PrClientErrorKind::Timeout
                | PrClientErrorKind::Transport
                | PrClientErrorKind::UpstreamUnavailable
                | PrClientErrorKind::Throttled
        )
    }
}

impl fmt::Display for PrClientError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.reason(), self.detail)
    }
}

impl std::error::Error for PrClientError {}

/// Budget shared by every request of one logical operation.
#[derive(Clone, Debug)]
pub struct PrRequestDeadline {
    started: tokio::time::Instant,
    budget: Duration,
    request_count: Arc<AtomicUsize>,
}

impl PrRequestDeadline {
    pub fn new(budget: Duration) -> Self {
        Self {
            started: tokio::time::Instant::now(),
            budget,
            request_count: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn record_request(&self) {
        self.request_count.fetch_add(1, Ordering::Relaxed);
    }

    pub fn request_count(&self) -> usize {
        self.request_count.load(Ordering::Relaxed)
    }

    pub fn remaining(&self) -> Duration {
        self.budget.saturating_sub(self.started.elapsed())
    }

    pub(crate) fn request_timeout(
        &self,
        write: bool,
        context: &'static str,
    ) -> Result<Duration, PrClientError> {
        let remaining = self.remaining();
        if remaining.is_zero() {
            let error = PrClientError::new(
                PrClientErrorKind::DeadlineExceeded,
                format!("{context}: the operation deadline expired"),
            );
            return Err(if write {
                error.with_write_outcome(Some(PrWriteOutcome::NotApplied))
            } else {
                error
            });
        }
        Ok(remaining.min(http::REQUEST_TIMEOUT))
    }
}

/// A project in the configured collection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestProject {
    pub id: String,
    pub name: String,
}

/// A Git repository in the addressed project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestRepository {
    pub id: String,
    pub name: String,
    pub project_id: String,
    pub project_name: String,
    pub default_branch: Option<String>,
    pub web_url: Option<String>,
    pub remote_url: Option<String>,
    pub is_fork: Option<bool>,
}

/// A branch head returned by the refs endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestBranch {
    pub ref_name: String,
    pub object_id: String,
}

/// A pull request record as exposed by the client port.
#[derive(Clone, Debug, PartialEq)]
pub struct PullRequest {
    pub id: i64,
    pub repository_id: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub is_draft: Option<bool>,
    pub source_ref_name: Option<String>,
    pub target_ref_name: Option<String>,
    pub merge_status: Option<String>,
    pub created_by: Option<models::IdentityRef>,
    pub creation_date: Option<String>,
    pub closed_date: Option<String>,
    pub merged_date: Option<String>,
    pub last_merge_source_commit: Option<String>,
    pub last_merge_target_commit: Option<String>,
    pub last_merge_commit: Option<String>,
    pub merge_id: Option<String>,
    pub url: Option<String>,
    pub raw: PullRequestRecord,
}

impl From<PullRequestRecord> for PullRequest {
    fn from(record: PullRequestRecord) -> Self {
        Self {
            id: record.pull_request_id,
            repository_id: record.repository.as_ref().map(|repo| repo.id.clone()),
            title: record.title.clone(),
            description: record.description.clone(),
            status: record.status.clone(),
            is_draft: record.is_draft,
            source_ref_name: record.source_ref_name.clone(),
            target_ref_name: record.target_ref_name.clone(),
            merge_status: record.merge_status.clone(),
            created_by: record.created_by.clone(),
            creation_date: record.creation_date.clone(),
            closed_date: record.closed_date.clone(),
            merged_date: record.merged_date.clone(),
            last_merge_source_commit: record
                .last_merge_source_commit
                .as_ref()
                .map(|commit| commit.commit_id.clone()),
            last_merge_target_commit: record
                .last_merge_target_commit
                .as_ref()
                .map(|commit| commit.commit_id.clone()),
            last_merge_commit: record
                .last_merge_commit
                .as_ref()
                .map(|commit| commit.commit_id.clone()),
            merge_id: record.merge_id.clone(),
            url: record.url.clone(),
            raw: record,
        }
    }
}

/// Public port for the Git pull request surface.
#[async_trait]
pub trait PullRequestClient: Send + Sync {
    fn api_version(&self) -> PrApiVersion;
    fn collection_base(&self) -> &str;
    fn deadline(&self) -> PrRequestDeadline;

    async fn get_project(
        &self,
        project: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PullRequestProject, PrClientError>;

    async fn list_repositories(
        &self,
        project_id: &str,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestRepository>, PrClientError>;

    async fn list_refs(
        &self,
        project_id: &str,
        repository_id: &str,
        prefix: Option<&str>,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestBranch>, PrClientError>;
}

/// Narrow port for revision-guarded WorkItem artifact links.
///
/// The link methods are added with the WorkItem increment; keeping the port
/// distinct ensures pull request calls never mutate unrelated WIT relations.
pub trait PullRequestLinks: Send + Sync {}

/// Configuration for [`AzurePullRequestClient`].
#[derive(Clone)]
pub struct PullRequestClientConfig {
    pub endpoint: String,
    pub organization: Option<String>,
    pub pat: PersonalAccessToken,
    pub ca_cert: Option<String>,
    pub api_version: Option<String>,
    pub max_body_bytes: usize,
    pub operation_budget: Duration,
}

impl fmt::Debug for PullRequestClientConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PullRequestClientConfig")
            .field("endpoint", &self.endpoint)
            .field("organization", &self.organization)
            .field("pat", &"[REDACTED]")
            .field("ca_cert", &self.ca_cert)
            .field("api_version", &self.api_version)
            .field("max_body_bytes", &self.max_body_bytes)
            .field("operation_budget", &self.operation_budget)
            .finish()
    }
}

impl PullRequestClientConfig {
    pub fn new(endpoint: impl Into<String>, pat: impl Into<PersonalAccessToken>) -> Self {
        Self {
            endpoint: endpoint.into(),
            organization: None,
            pat: pat.into(),
            ca_cert: None,
            api_version: None,
            max_body_bytes: http::MAX_BODY_BYTES,
            operation_budget: DEFAULT_OPERATION_BUDGET,
        }
    }
}

/// `reqwest`-backed implementation of [`PullRequestClient`].
pub struct AzurePullRequestClient {
    http: PrHttp,
    api: PrApiVersion,
    collection_base: String,
    operation_budget: Duration,
}

impl fmt::Debug for AzurePullRequestClient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AzurePullRequestClient")
            .field("api", &self.api)
            .field("collection_base", &self.collection_base)
            .finish_non_exhaustive()
    }
}

impl AzurePullRequestClient {
    pub fn new(config: PullRequestClientConfig) -> Result<Self, PrClientError> {
        if config.pat.is_empty() {
            return Err(PrClientError::new(
                PrClientErrorKind::ConfigurationError,
                "a personal access token is required for the pull request API",
            ));
        }
        let endpoint = config.endpoint.trim().trim_end_matches('/');
        let endpoint_url = crate::resilience::parse_secure_endpoint(endpoint).map_err(|error| {
            PrClientError::new(PrClientErrorKind::ConfigurationError, error.to_string())
        })?;
        if endpoint_url.query().is_some() || endpoint_url.fragment().is_some() {
            return Err(PrClientError::new(
                PrClientErrorKind::ConfigurationError,
                "the Azure DevOps endpoint must not carry a query or fragment",
            ));
        }
        let api = match config.api_version.as_deref() {
            Some(raw) => PrApiVersion::parse(raw).ok_or_else(|| {
                PrClientError::new(
                    PrClientErrorKind::UnsupportedApiVersion,
                    format!("the configured api version {raw:?} is not one of 6.0, 7.0, 7.1"),
                )
            })?,
            None => profile::default_api_version(&endpoint_url),
        };
        let base = collection_base(
            &endpoint_url,
            config.organization.as_deref(),
            profile::has_collection_segment(&endpoint_url),
        )?;
        let collection_base = base.as_str().trim_end_matches('/').to_string();
        let http = PrHttp::new(
            base,
            config.pat,
            config.ca_cert.as_deref(),
            config.max_body_bytes,
        )?;
        Ok(Self {
            http,
            api,
            collection_base,
            operation_budget: config.operation_budget,
        })
    }

    fn dispatch(
        &self,
        context: &'static str,
        method: Method,
        segments: Vec<String>,
        api_version: &'static str,
    ) -> Dispatch<'static> {
        Dispatch::new(context, method, segments, api_version)
    }

    async fn fetch_pages<T: serde::de::DeserializeOwned>(
        &self,
        mut dispatch: Dispatch<'_>,
        deadline: &PrRequestDeadline,
        resource: &'static str,
    ) -> Result<Vec<T>, PrClientError> {
        let mut values = Vec::new();
        let mut continuation: Option<String> = None;
        let mut seen = HashSet::new();
        let base_query = dispatch.query.clone();
        for _ in 0..1024 {
            dispatch.query = base_query.clone();
            if let Some(token) = &continuation {
                dispatch
                    .query
                    .push(("continuationToken".to_string(), token.clone()));
            }
            let page: WirePage<T> = self.http.read(&dispatch, deadline.clone()).await?;
            if let Some(count) = page.count
                && count != page.value.len() as u64
            {
                return Err(PrClientError::new(
                    PrClientErrorKind::UnexpectedResponse,
                    format!("{resource}: the page count does not match its contents"),
                ));
            }
            values.extend(page.value);
            match page.continuation_token {
                None => return Ok(values),
                Some(token) if token.is_empty() => return Ok(values),
                Some(token) => {
                    if !seen.insert(token.clone()) {
                        return Err(PrClientError::new(
                            PrClientErrorKind::UnexpectedResponse,
                            format!("{resource}: the continuation token repeats"),
                        ));
                    }
                    continuation = Some(token);
                }
            }
        }
        Err(PrClientError::new(
            PrClientErrorKind::UnexpectedResponse,
            format!("{resource}: too many continuation pages"),
        ))
    }
}

#[derive(serde::Deserialize)]
#[serde(
    rename_all = "camelCase",
    bound(deserialize = "T: serde::Deserialize<'de>")
)]
struct WirePage<T> {
    #[serde(default)]
    value: Vec<T>,
    #[serde(default)]
    count: Option<u64>,
    #[serde(default)]
    continuation_token: Option<String>,
}

#[async_trait]
impl PullRequestClient for AzurePullRequestClient {
    fn api_version(&self) -> PrApiVersion {
        self.api
    }

    fn collection_base(&self) -> &str {
        &self.collection_base
    }

    fn deadline(&self) -> PrRequestDeadline {
        PrRequestDeadline::new(self.operation_budget)
    }

    async fn get_project(
        &self,
        project: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PullRequestProject, PrClientError> {
        let segment = text_segment(project, "project")?;
        let segments = vec!["_apis".to_string(), "projects".to_string(), segment];
        let dispatch = self.dispatch("get_project", Method::GET, segments, self.api.major_minor());
        let project: ProjectRef = self.http.read(&dispatch, deadline).await?;
        let id = guid(&project.id, "project id")?;
        if project.name.trim().is_empty() {
            return Err(PrClientError::new(
                PrClientErrorKind::UnexpectedResponse,
                "get_project: the response carries no project name",
            ));
        }
        Ok(PullRequestProject {
            id,
            name: project.name,
        })
    }

    async fn list_repositories(
        &self,
        project_id: &str,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestRepository>, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        let segments = vec![
            project_id.clone(),
            "_apis".to_string(),
            "git".to_string(),
            "repositories".to_string(),
        ];
        let dispatch = self.dispatch(
            "list_repositories",
            Method::GET,
            segments,
            self.api.major_minor(),
        );
        let records: Vec<RepositoryRecord> = self
            .fetch_pages(dispatch, &deadline, "list_repositories")
            .await?;
        let mut repositories = Vec::with_capacity(records.len());
        for record in records {
            let id = guid(&record.id, "repository id")?;
            if record.name.trim().is_empty() {
                return Err(PrClientError::new(
                    PrClientErrorKind::UnexpectedResponse,
                    "list_repositories: a repository carries no name",
                ));
            }
            let project = record.project;
            if !project.id.trim().is_empty() {
                let reported = guid(&project.id, "repository project id")?;
                if !reported.eq_ignore_ascii_case(&project_id) {
                    return Err(PrClientError::new(
                        PrClientErrorKind::UnexpectedResponse,
                        "list_repositories: a repository belongs to another project",
                    ));
                }
            }
            let project_name = if project.name.trim().is_empty() {
                String::new()
            } else {
                project.name
            };
            repositories.push(PullRequestRepository {
                id,
                name: record.name,
                project_id: project_id.clone(),
                project_name,
                default_branch: record
                    .default_branch
                    .filter(|branch| !branch.trim().is_empty()),
                web_url: record.web_url.filter(|url| !url.trim().is_empty()),
                remote_url: record.remote_url.filter(|url| !url.trim().is_empty()),
                is_fork: record.is_fork,
            });
        }
        Ok(repositories)
    }

    async fn list_refs(
        &self,
        project_id: &str,
        repository_id: &str,
        prefix: Option<&str>,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestBranch>, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        let repository_id = guid(repository_id, "repository_id")?;
        let prefix = prefix.unwrap_or("");
        if prefix.chars().any(char::is_control) {
            return Err(PrClientError::invalid_argument(
                "prefix must not contain control characters",
            ));
        }
        let segments = vec![
            project_id,
            "_apis".to_string(),
            "git".to_string(),
            "repositories".to_string(),
            repository_id,
            "refs".to_string(),
        ];
        let filter = format!("heads/{prefix}");
        let dispatch = self
            .dispatch("list_refs", Method::GET, segments, self.api.major_minor())
            .with_query(vec![("filter".to_string(), filter)]);
        let records: Vec<RefRecord> = self.fetch_pages(dispatch, &deadline, "list_refs").await?;
        let expected = format!("refs/heads/{prefix}");
        let mut branches = Vec::with_capacity(records.len());
        for record in records {
            if !record.name.starts_with("refs/heads/") || !record.name.starts_with(&expected) {
                continue;
            }
            if record.name.chars().any(char::is_control) || record.name.len() < "refs/heads/".len()
            {
                return Err(PrClientError::new(
                    PrClientErrorKind::UnexpectedResponse,
                    "list_refs: a branch name is malformed",
                ));
            }
            let object_id = object_id(&record.object_id)?;
            branches.push(PullRequestBranch {
                ref_name: record.name,
                object_id,
            });
        }
        Ok(branches)
    }
}

impl PullRequestLinks for AzurePullRequestClient {}

#[derive(serde::Deserialize)]
struct _UnusedPullRequestRecordCheck {
    #[serde(default)]
    _record: Option<PullRequestRecord>,
}

fn collection_base(
    endpoint: &Url,
    organization: Option<&str>,
    has_collection: bool,
) -> Result<Url, PrClientError> {
    let has_organization_segment = organization.is_some_and(|organization| {
        endpoint
            .path_segments()
            .and_then(|mut segments| segments.next())
            .is_some_and(|segment| segment.eq_ignore_ascii_case(organization.trim()))
    });
    let organization_is_in_legacy_host = endpoint
        .host_str()
        .is_some_and(|host| host.to_ascii_lowercase().ends_with(".visualstudio.com"));
    let mut base = endpoint.clone();
    {
        let mut segments = base.path_segments_mut().map_err(|_| {
            PrClientError::new(
                PrClientErrorKind::ConfigurationError,
                "the pull request endpoint cannot accept path segments",
            )
        })?;
        segments.pop_if_empty();
        if !has_collection
            && !has_organization_segment
            && !organization_is_in_legacy_host
            && let Some(organization) = organization
            && !organization.trim().is_empty()
        {
            segments.push(organization.trim());
        }
    }
    Ok(base)
}

fn text_segment(value: &str, field: &'static str) -> Result<String, PrClientError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(PrClientError::invalid_argument(format!(
            "{field} must be a non-empty name or ID"
        )));
    }
    Ok(trimmed.to_string())
}

fn guid(value: &str, field: &'static str) -> Result<String, PrClientError> {
    let trimmed = value.trim();
    if !is_guid(trimmed) || is_nil_guid(trimmed) {
        return Err(PrClientError::invalid_argument(format!(
            "{field} must be a non-nil GUID"
        )));
    }
    Ok(trimmed.to_ascii_lowercase())
}

fn is_guid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            *byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

fn is_nil_guid(value: &str) -> bool {
    value.bytes().all(|byte| byte == b'-' || byte == b'0')
}

fn object_id(value: &str) -> Result<String, PrClientError> {
    if value.len() != 40 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(PrClientError::new(
            PrClientErrorKind::UnexpectedResponse,
            "list_refs: a branch carries no full SHA-1 object ID",
        ));
    }
    Ok(value.to_ascii_lowercase())
}

/// Build an operation deadline from the configured budget.
pub fn deadline_with_budget(seconds: u64) -> PrRequestDeadline {
    PrRequestDeadline::new(Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_debug_is_redacted() {
        let token = PersonalAccessToken::new("super-secret");
        assert_eq!(format!("{token:?}"), "PersonalAccessToken([REDACTED])");
        assert!(!format!("{token:?}").contains("super-secret"));
    }

    #[test]
    fn invalid_guid_and_object_id_are_rejected() {
        assert!(guid("not-a-guid", "project").is_err());
        assert!(guid("00000000-0000-0000-0000-000000000000", "project").is_err());
        assert!(object_id("abc").is_err());
        assert!(object_id(&"A".repeat(40)).is_ok());
    }
}
