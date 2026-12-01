//! Dedicated REST adapter for the Azure DevOps dashboard, widget and widget
//! catalog APIs.
//!
//! Why a separate adapter instead of the generated SDK: the SDK forces a team
//! segment, rewrites the api-version globally and collapses "widgets absent"
//! into "widgets empty". This surface needs a per-endpoint preview version, a
//! single dispatch per write and an exact absent/null distinction, so it talks
//! to `reqwest` directly and reuses the connection rules of the existing client
//! (HTTPS-or-loopback, custom CA, credentials).
//!
//! The supported REST profiles and public behavior are described in
//! `docs/dashboard-crud-design.md`; sanitized response shapes and provenance
//! are maintained with the dashboard integration fixtures.

mod http;
mod models;

pub use models::{
    AddWidgetRequest, CreateDashboardRequest, DashboardRecord, DashboardScopeKind, Explicit,
    GridPosition, ProjectRecord, RefreshInterval, SettingsFormatVersion, TeamRecord,
    UpdateDashboardMetadataRequest, UpdateWidgetRequest, WidgetCatalogEntry, WidgetRecord,
    WidgetSize,
};
use models::{
    DASHBOARD_SCOPE_PROJECT, DASHBOARD_SCOPE_TEAM, WireDashboard, WireDashboardRef, WireList,
    WirePosition, WireProject, WireSettingsVersion, WireSize, WireTeam, WireWidget, WireWidgetType,
    WireWidgetTypes,
};

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Method;
use url::Url;

use http::{DashboardHttp, Dispatch};

fn dashboard_record(wire: WireDashboard) -> DashboardRecord {
    DashboardRecord {
        id: wire.id,
        name: wire.name,
        description: wire.description,
        revision: wire.etag,
        // The dashboard REST `url` property is a self link to the API resource,
        // not a verified portal route. Do not publish it as `web_url`.
        web_url: None,
        scope_kind: wire.dashboard_scope.map(|scope| match scope.as_str() {
            DASHBOARD_SCOPE_PROJECT => DashboardScopeKind::Project,
            DASHBOARD_SCOPE_TEAM => DashboardScopeKind::Team,
            _ => DashboardScopeKind::Unknown(scope),
        }),
        refresh: wire.refresh_interval.map(RefreshInterval::from_rest_value),
        position: wire.position,
        owner_id: wire.owner_id,
        team_id: wire.group_id,
        widgets: wire
            .widgets
            .map(|widgets| widgets.into_iter().map(widget_record).collect()),
    }
}

fn widget_record(wire: WireWidget) -> WidgetRecord {
    WidgetRecord {
        id: wire.id,
        name: wire.name,
        revision: wire.etag,
        contribution_id: wire.contribution_id,
        position: wire.position.map(|position| GridPosition {
            row: position.row,
            column: position.column,
        }),
        size: wire.size.map(|size| WidgetSize {
            rows: size.row_span,
            columns: size.column_span,
        }),
        settings: wire.settings,
        settings_version: wire.settings_version.map(|version| SettingsFormatVersion {
            major: version.major,
            minor: version.minor,
            patch: version.patch,
        }),
    }
}

fn project_record(wire: WireProject) -> ProjectRecord {
    ProjectRecord {
        id: wire.id,
        name: wire.name,
    }
}

fn team_record(wire: WireTeam) -> TeamRecord {
    TeamRecord {
        id: wire.id,
        name: wire.name,
        description: wire.description,
    }
}

fn widget_catalog_entry(wire: WireWidgetType) -> WidgetCatalogEntry {
    WidgetCatalogEntry {
        contribution_id: wire.contribution_id,
        name: wire.name,
        description: wire.description,
        visible: wire.is_visible_from_catalog,
        enabled: wire.is_enabled,
        allowed_sizes: wire
            .allowed_sizes
            .into_iter()
            .map(|size| WidgetSize {
                rows: size.row_span,
                columns: size.column_span,
            })
            .collect(),
    }
}

/// The api-version profiles the dashboard client accepts.
///
/// Server 2020 → 6.0, Server 2022 → 7.0, Server 2022.1 and Azure DevOps
/// Services → 7.1. Only these three are accepted; an explicit setting outside
/// the set is rejected at construction so the dashboard surface never guesses
/// a version it cannot support.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ApiVersion {
    /// Azure DevOps Server 2020.
    V6_0,
    /// Azure DevOps Server 2022.
    V7_0,
    /// Azure DevOps Server 2022.1 and Azure DevOps Services.
    V7_1,
}

impl ApiVersion {
    /// Every profile this client supports.
    pub const SUPPORTED: [ApiVersion; 3] = [Self::V6_0, Self::V7_0, Self::V7_1];

    /// Parse a configured value. Accepts `6.0`, `7.1` and any suffixed form
    /// (`7.1-preview.3`), because `ADO_API_VERSION` historically carried one.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.split('-').next()?.trim() {
            "6.0" => Some(Self::V6_0),
            "7.0" => Some(Self::V7_0),
            "7.1" => Some(Self::V7_1),
            _ => None,
        }
    }

    /// The plain `major.minor` used by Core and WIT endpoints.
    pub fn major_minor(self) -> &'static str {
        match self {
            Self::V6_0 => "6.0",
            Self::V7_0 => "7.0",
            Self::V7_1 => "7.1",
        }
    }

    /// The dashboard-service version uses the `-preview.3` suffix.
    pub fn dashboards(self) -> &'static str {
        match self {
            Self::V6_0 => "6.0-preview.3",
            Self::V7_0 => "7.0-preview.3",
            Self::V7_1 => "7.1-preview.3",
        }
    }

    /// The widget endpoint version uses the `-preview.2` suffix.
    pub fn widgets(self) -> &'static str {
        match self {
            Self::V6_0 => "6.0-preview.2",
            Self::V7_0 => "7.0-preview.2",
            Self::V7_1 => "7.1-preview.2",
        }
    }

    /// The widget catalog version uses the `-preview.1` suffix.
    pub fn widget_types(self) -> &'static str {
        match self {
            Self::V6_0 => "6.0-preview.1",
            Self::V7_0 => "7.0-preview.1",
            Self::V7_1 => "7.1-preview.1",
        }
    }
}

/// Whether a write was stored. Travels with every write error so a caller never
/// has to guess from a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    /// The server answered, so nothing was applied.
    NotApplied,
    /// The request may or may not have been applied; read the target.
    Unknown,
    /// Azure DevOps confirmed the change.
    Applied,
}

impl WriteOutcome {
    /// The token used on the wire result (spec §«Единый результат»).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotApplied => "not_applied",
            Self::Unknown => "unknown",
            Self::Applied => "applied",
        }
    }
}

/// The result of a confirmed write.
///
/// A 2xx with an unusable body is `AppliedWithoutResult`, never an error and
/// never a made-up object (spec §«Обрыв и частичный результат»).
#[derive(Clone, Debug, PartialEq)]
pub enum Mutation<T> {
    /// The write was applied and Azure DevOps described the result.
    Applied(T),
    /// The write was applied and Azure DevOps did not describe the result.
    AppliedWithoutResult,
}

/// Limited classification of a client failure. Raw bodies never reach this type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DashboardClientErrorKind {
    /// The caller supplied something the local contract rejects.
    InvalidArgument,
    /// The endpoint, credential or CA setup cannot be used.
    ConfigurationError,
    /// `ADO_API_VERSION` names a profile this client does not speak.
    UnsupportedApiVersion,
    /// The operation is not safe on this profile.
    UnsupportedOperation,
    NotFound,
    Unauthenticated,
    AccessDenied,
    /// A revision the caller based its write on is no longer current (409/412).
    Conflict,
    Throttled,
    /// The server answered with a redirect, which is never followed.
    Redirect,
    UpstreamRejected,
    UpstreamUnavailable,
    /// The body is not the shape this endpoint documents.
    UnexpectedResponse,
    ResponseTooLarge,
    Timeout,
    Transport,
    DeadlineExceeded,
    WriteOutcomeUnknown,
}

impl DashboardClientErrorKind {
    /// The stable reason token shared by the CLI and the MCP result.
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

/// A classified dashboard client failure.
///
/// `detail` never contains the upstream body, headers, credentials or widget
/// settings (spec §«Доступ»), so it is safe to print and to log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DashboardClientError {
    kind: DashboardClientErrorKind,
    detail: String,
    status: Option<u16>,
    write_outcome: Option<WriteOutcome>,
    retry_after: Option<Duration>,
}

impl DashboardClientError {
    /// Build an error from a classification and a safe detail string.
    ///
    /// Public because every alternative [`DashboardClient`] implementation
    /// reports its failures through this type.
    pub fn new(kind: DashboardClientErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            status: None,
            write_outcome: None,
            retry_after: None,
        }
    }

    /// Build an error that carries the HTTP status it was classified from.
    pub fn with_status(
        kind: DashboardClientErrorKind,
        status: u16,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            detail: detail.into(),
            status: Some(status),
            write_outcome: None,
            retry_after: None,
        }
    }

    /// A write whose dispatch happened but whose result cannot be known.
    pub fn write_unknown(context: &str, reason: &str) -> Self {
        Self {
            kind: DashboardClientErrorKind::WriteOutcomeUnknown,
            detail: format!("{context}: the change could not be confirmed ({reason})"),
            status: None,
            write_outcome: Some(WriteOutcome::Unknown),
            retry_after: None,
        }
    }

    /// A target the implementation could not read.
    ///
    /// Public because every alternative `DashboardClient` implementation needs
    /// to report the same classified failures.
    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(DashboardClientErrorKind::NotFound, detail)
    }

    /// An operation the implementation cannot perform safely.
    pub fn unsupported_operation(detail: impl Into<String>) -> Self {
        Self::new(DashboardClientErrorKind::UnsupportedOperation, detail)
    }

    /// Attach the known write outcome.
    pub fn with_write_outcome(mut self, outcome: Option<WriteOutcome>) -> Self {
        self.write_outcome = outcome;
        self
    }

    /// Attach a parsed `Retry-After`.
    pub fn with_retry_after(mut self, retry_after: Option<Duration>) -> Self {
        self.retry_after = retry_after;
        self
    }

    /// Limited classification.
    pub fn kind(&self) -> DashboardClientErrorKind {
        self.kind
    }

    /// Stable reason token for the CLI/MCP envelope.
    pub fn reason(&self) -> &'static str {
        self.kind.reason()
    }

    /// Readable explanation, free of upstream bodies and secrets.
    pub fn detail(&self) -> &str {
        &self.detail
    }

    /// HTTP status when the failure came from a response.
    pub fn status(&self) -> Option<u16> {
        self.status
    }

    /// Known write outcome; `None` for reads and local failures.
    pub fn write_outcome(&self) -> Option<WriteOutcome> {
        self.write_outcome
    }

    /// A correctly parsed `Retry-After`, if the response carried one.
    pub fn retry_after(&self) -> Option<Duration> {
        self.retry_after
    }

    /// Whether a *read* may be replayed. Writes are never replayed.
    pub(crate) fn is_retryable(&self) -> bool {
        matches!(
            self.kind,
            DashboardClientErrorKind::Timeout
                | DashboardClientErrorKind::Transport
                | DashboardClientErrorKind::UpstreamUnavailable
                | DashboardClientErrorKind::Throttled
        )
    }
}

impl fmt::Display for DashboardClientError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.reason(), self.detail)
    }
}

impl std::error::Error for DashboardClientError {}

/// The budget one logical operation may spend, shared by every request it makes.
///
/// Reading it before each attempt keeps an optional or repeated read from
/// outliving the operation (spec: 15 s budget, 8 s per request).
#[derive(Clone, Debug)]
pub struct RequestDeadline {
    started: tokio::time::Instant,
    budget: Duration,
    request_count: Arc<AtomicUsize>,
}

/// The default budget for one dashboard operation.
pub const DEFAULT_OPERATION_BUDGET: Duration = Duration::from_secs(15);

impl RequestDeadline {
    /// Start a deadline that expires after `budget`.
    pub fn new(budget: Duration) -> Self {
        Self {
            started: tokio::time::Instant::now(),
            budget,
            request_count: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Record one outbound request attempt, including a failed connection or
    /// an allowed read replay.
    pub fn record_request(&self) {
        self.request_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Number of outbound HTTP attempts made for this operation so far.
    pub fn request_count(&self) -> usize {
        self.request_count.load(Ordering::Relaxed)
    }

    /// Time left in the operation.
    pub fn remaining(&self) -> Duration {
        self.budget.saturating_sub(self.started.elapsed())
    }

    /// The timeout for the next request, or a classified failure when the
    /// operation has no budget left.
    pub(crate) fn request_timeout(
        &self,
        write: bool,
        context: &'static str,
    ) -> Result<Duration, DashboardClientError> {
        let remaining = self.remaining();
        if remaining.is_zero() {
            let error = DashboardClientError::new(
                DashboardClientErrorKind::DeadlineExceeded,
                format!("{context}: the operation deadline expired"),
            );
            // Nothing was dispatched, so a write is definitively not applied.
            return Err(if write {
                error.with_write_outcome(Some(WriteOutcome::NotApplied))
            } else {
                error
            });
        }
        Ok(remaining.min(http::REQUEST_TIMEOUT))
    }
}

/// Where a dashboard lives. The team segment is part of the URL, and an object
/// is only addressable inside the scope it was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DashboardScope {
    /// A project dashboard.
    Project { project_id: String },
    /// A team dashboard inside a project.
    Team { project_id: String, team_id: String },
}

impl DashboardScope {
    /// A project-scoped dashboard reference.
    pub fn project(project_id: impl Into<String>) -> Self {
        Self::Project {
            project_id: project_id.into(),
        }
    }

    /// A team-scoped dashboard reference.
    pub fn team(project_id: impl Into<String>, team_id: impl Into<String>) -> Self {
        Self::Team {
            project_id: project_id.into(),
            team_id: team_id.into(),
        }
    }

    /// The owning project ID.
    pub fn project_id(&self) -> &str {
        match self {
            Self::Project { project_id } | Self::Team { project_id, .. } => project_id,
        }
    }

    /// The owning team ID, when this is a team scope.
    pub fn team_id(&self) -> Option<&str> {
        match self {
            Self::Project { .. } => None,
            Self::Team { team_id, .. } => Some(team_id),
        }
    }

    /// Validated path segments that select the scope.
    fn segments(&self) -> Result<Vec<String>, DashboardClientError> {
        let mut segments = vec![guid(self.project_id(), "project_id")?];
        if let Some(team_id) = self.team_id() {
            segments.push(guid(team_id, "team_id")?);
        }
        Ok(segments)
    }
}

/// A personal access token that stays distinct from ordinary strings.
///
/// Formatting always redacts the value. The transport can access the token
/// only through the explicit `expose_secret` method.
#[derive(Clone, Default)]
pub struct PersonalAccessToken(String);

impl PersonalAccessToken {
    /// Store a token supplied by the existing configuration source.
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    /// Whether this token has no value.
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

/// Construction input for [`AzureDashboardClient`].
///
/// Mirrors the settings the existing client already reads, so both surfaces
/// come from one configuration (Task 3 wires it into `create_modules`).
#[derive(Clone)]
pub struct DashboardClientConfig {
    /// Collection or organization base, e.g. `https://tfs.example.com/tfs/DefaultCollection`.
    pub endpoint: String,
    /// Organization name appended when the base carries no collection segment.
    pub organization: Option<String>,
    /// Personal access token. Never logged and never formatted.
    pub pat: PersonalAccessToken,
    /// Optional custom root CA (PEM or DER file) for an on-prem certificate.
    pub ca_cert: Option<String>,
    /// Explicit REST profile (`6.0`, `7.0`, `7.1`, optionally suffixed).
    pub api_version: Option<String>,
    /// Cap on a decoded response body.
    pub max_body_bytes: usize,
    /// Budget for one logical operation.
    pub operation_budget: Duration,
}

impl std::fmt::Debug for DashboardClientConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DashboardClientConfig")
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

impl DashboardClientConfig {
    /// Minimal configuration: endpoint plus token. Everything optional is unset.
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

/// The dashboard REST surface, as the operations layer needs it.
///
/// Every method takes the operation's [`RequestDeadline`] so the caller owns the
/// budget, and every write is dispatched exactly once.
#[async_trait]
pub trait DashboardClient: Send + Sync {
    /// The REST profile this client speaks.
    fn api_version(&self) -> ApiVersion;

    /// The normalized REST base every path is appended to (no trailing slash).
    fn collection_base(&self) -> &str;

    /// A deadline for one operation, using the configured budget.
    fn deadline(&self) -> RequestDeadline;

    /// Core `projects/get`, accepting a name or an ID.
    async fn get_project(
        &self,
        project: &str,
        deadline: RequestDeadline,
    ) -> Result<ProjectRecord, DashboardClientError>;

    /// Core `teams/get` for a project, one upstream page at a time.
    async fn list_teams(
        &self,
        project_id: &str,
        top: u32,
        skip: u32,
        deadline: RequestDeadline,
    ) -> Result<Vec<TeamRecord>, DashboardClientError>;

    /// Core `teams/get` for a single team, used to verify a team scope.
    async fn get_team(
        &self,
        project_id: &str,
        team_id: &str,
        deadline: RequestDeadline,
    ) -> Result<TeamRecord, DashboardClientError>;

    /// The project dashboard directory (`P/_apis/dashboard/dashboards`).
    async fn list_dashboards(
        &self,
        project_id: &str,
        deadline: RequestDeadline,
    ) -> Result<Vec<DashboardRecord>, DashboardClientError>;

    /// One dashboard; its embedded widget collection may be absent.
    async fn get_dashboard(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        deadline: RequestDeadline,
    ) -> Result<DashboardRecord, DashboardClientError>;

    /// Create an empty dashboard in the given scope.
    async fn create_dashboard(
        &self,
        scope: &DashboardScope,
        request: &CreateDashboardRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<DashboardRecord>, DashboardClientError>;

    /// Replace writable metadata at the revision carried by
    /// `request.expected_revision`.
    async fn replace_dashboard_metadata(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        request: &UpdateDashboardMetadataRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<DashboardRecord>, DashboardClientError>;

    /// Delete a dashboard and, implicitly, all of its widgets.
    async fn delete_dashboard(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        deadline: RequestDeadline,
    ) -> Result<(), DashboardClientError>;

    /// The widget collection of a dashboard.
    async fn get_widgets(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        deadline: RequestDeadline,
    ) -> Result<Vec<WidgetRecord>, DashboardClientError>;

    /// One widget, with its settings and revision.
    async fn get_widget(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        widget_id: &str,
        deadline: RequestDeadline,
    ) -> Result<WidgetRecord, DashboardClientError>;

    /// Add one catalog widget at fixed coordinates.
    async fn create_widget(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        request: &AddWidgetRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<WidgetRecord>, DashboardClientError>;

    /// Partially update one widget at the revision carried by
    /// `request.expected_revision`.
    async fn patch_widget(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        widget_id: &str,
        request: &UpdateWidgetRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<WidgetRecord>, DashboardClientError>;

    /// Remove one widget; the dashboard and the widget's source data stay.
    async fn delete_widget(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        widget_id: &str,
        deadline: RequestDeadline,
    ) -> Result<(), DashboardClientError>;

    /// The project widget catalog (`P/_apis/dashboard/widgettypes`).
    async fn get_widget_types(
        &self,
        project_id: &str,
        deadline: RequestDeadline,
    ) -> Result<Vec<WidgetCatalogEntry>, DashboardClientError>;
}

/// `reqwest`-backed implementation of [`DashboardClient`].
pub struct AzureDashboardClient {
    http: DashboardHttp,
    api: ApiVersion,
    collection_base: String,
    operation_budget: Duration,
    /// `0` on cloud (documented zero-based) and `1` on a server, whose
    /// dashboard API rejects row or column `0` and stores the top-left cell as
    /// `{row: 1, column: 1}` (observed on Server 2020).
    coordinate_basis: i32,
}

impl fmt::Debug for AzureDashboardClient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The token lives in the transport; it must never reach a log line.
        formatter
            .debug_struct("AzureDashboardClient")
            .field("api", &self.api)
            .field("collection_base", &self.collection_base)
            .field("coordinate_basis", &self.coordinate_basis)
            .finish_non_exhaustive()
    }
}

impl AzureDashboardClient {
    /// Validate the configuration and build the transport.
    ///
    /// Fails only for the dashboard surface: the work item client keeps its own
    /// configuration, so an unsupported dashboard profile never removes access
    /// to the operations that already work.
    pub fn new(config: DashboardClientConfig) -> Result<Self, DashboardClientError> {
        if config.pat.is_empty() {
            return Err(DashboardClientError::new(
                DashboardClientErrorKind::ConfigurationError,
                "a personal access token is required for the dashboard API",
            ));
        }
        let endpoint = config.endpoint.trim().trim_end_matches('/');
        let endpoint_url = crate::resilience::parse_secure_endpoint(endpoint).map_err(|error| {
            DashboardClientError::new(
                DashboardClientErrorKind::ConfigurationError,
                error.to_string(),
            )
        })?;
        if endpoint_url.query().is_some() || endpoint_url.fragment().is_some() {
            return Err(DashboardClientError::new(
                DashboardClientErrorKind::ConfigurationError,
                "the Azure DevOps endpoint must not carry a query or fragment",
            ));
        }

        let api = match config.api_version.as_deref() {
            Some(raw) => ApiVersion::parse(raw).ok_or_else(|| {
                DashboardClientError::new(
                    DashboardClientErrorKind::UnsupportedApiVersion,
                    format!("the configured api version {raw:?} is not one of 6.0, 7.0, 7.1"),
                )
            })?,
            None => default_api_version(&endpoint_url),
        };

        let base = collection_base(
            &endpoint_url,
            config.organization.as_deref(),
            has_collection_segment(&endpoint_url),
        )?;
        let collection_base = base.as_str().trim_end_matches('/').to_string();
        let http = DashboardHttp::new(
            base,
            config.pat,
            config.ca_cert.as_deref(),
            config.max_body_bytes,
        )?;
        let coordinate_basis = if is_cloud_host(endpoint_url.host_str().unwrap_or_default()) {
            0
        } else {
            1
        };
        Ok(Self {
            http,
            api,
            collection_base,
            operation_budget: config.operation_budget,
            coordinate_basis,
        })
    }

    /// Translate a position reported by this profile back to the declared basis.
    fn normalize_position(
        &self,
        position: crate::dashboard::WirePosition,
    ) -> Result<GridPosition, DashboardClientError> {
        let row = position.row.checked_sub(self.coordinate_basis);
        let column = position.column.checked_sub(self.coordinate_basis);
        match (row, column) {
            (Some(row), Some(column)) if row >= 0 && column >= 0 => {
                Ok(GridPosition { row, column })
            }
            _ => Err(DashboardClientError::new(
                DashboardClientErrorKind::UnexpectedResponse,
                "widget position is invalid for the configured coordinate basis",
            )),
        }
    }

    /// Translate a declared position into the basis this profile expects.
    fn to_wire_position(
        &self,
        position: GridPosition,
    ) -> Result<WirePosition, DashboardClientError> {
        if position.row < 0 || position.column < 0 {
            return Err(DashboardClientError::new(
                DashboardClientErrorKind::InvalidArgument,
                "widget position must use non-negative grid coordinates",
            ));
        }
        let row = position.row.checked_add(self.coordinate_basis);
        let column = position.column.checked_add(self.coordinate_basis);
        match (row, column) {
            (Some(row), Some(column)) if row >= 0 && column >= 0 => {
                Ok(WirePosition { row, column })
            }
            _ => Err(DashboardClientError::new(
                DashboardClientErrorKind::InvalidArgument,
                "widget position is outside the supported coordinate range",
            )),
        }
    }

    fn normalize_widget(&self, widget: &mut WireWidget) -> Result<(), DashboardClientError> {
        if let Some(position) = widget.position {
            let position = self.normalize_position(position)?;
            widget.position = Some(WirePosition {
                row: position.row,
                column: position.column,
            });
        }
        Ok(())
    }

    fn normalize_dashboard(
        &self,
        dashboard: &mut WireDashboard,
    ) -> Result<(), DashboardClientError> {
        if let Some(widgets) = dashboard.widgets.as_mut() {
            for widget in widgets {
                self.normalize_widget(widget)?;
            }
        }
        Ok(())
    }

    fn dashboard_mutation(&self, mutation: Mutation<WireDashboard>) -> Mutation<DashboardRecord> {
        match mutation {
            Mutation::Applied(mut dashboard) => {
                if self.normalize_dashboard(&mut dashboard).is_ok() {
                    Mutation::Applied(dashboard_record(dashboard))
                } else {
                    Mutation::AppliedWithoutResult
                }
            }
            Mutation::AppliedWithoutResult => Mutation::AppliedWithoutResult,
        }
    }

    fn widget_mutation(&self, mutation: Mutation<WireWidget>) -> Mutation<WidgetRecord> {
        match mutation {
            Mutation::Applied(mut widget) => {
                if self.normalize_widget(&mut widget).is_ok() {
                    Mutation::Applied(widget_record(widget))
                } else {
                    Mutation::AppliedWithoutResult
                }
            }
            Mutation::AppliedWithoutResult => Mutation::AppliedWithoutResult,
        }
    }

    /// Widget-level path segments for a scope plus dashboard and optional widget.
    fn widget_segments(
        scope: &DashboardScope,
        dashboard_id: &str,
        widget_id: Option<&str>,
    ) -> Result<Vec<String>, DashboardClientError> {
        let mut segments = scope.segments()?;
        segments.push("_apis".to_string());
        segments.push("dashboard".to_string());
        segments.push("dashboards".to_string());
        segments.push(guid(dashboard_id, "dashboard_id")?);
        segments.push("widgets".to_string());
        if let Some(widget_id) = widget_id {
            segments.push(guid(widget_id, "widget_id")?);
        }
        Ok(segments)
    }

    /// Dashboard path segments for a scope plus dashboard.
    fn dashboard_segments(
        scope: &DashboardScope,
        dashboard_id: Option<&str>,
    ) -> Result<Vec<String>, DashboardClientError> {
        let mut segments = scope.segments()?;
        segments.push("_apis".to_string());
        segments.push("dashboard".to_string());
        segments.push("dashboards".to_string());
        if let Some(dashboard_id) = dashboard_id {
            segments.push(guid(dashboard_id, "dashboard_id")?);
        }
        Ok(segments)
    }

    fn project_segments(
        project_id: &str,
        rest: &[&str],
    ) -> Result<Vec<String>, DashboardClientError> {
        let mut segments = vec![guid(project_id, "project_id")?];
        segments.extend(rest.iter().map(|segment| (*segment).to_string()));
        Ok(segments)
    }

    fn dispatch(
        &self,
        context: &'static str,
        method: Method,
        segments: Vec<String>,
        api_version: &'static str,
    ) -> Dispatch<'static> {
        Dispatch {
            context,
            method,
            segments,
            query: Vec::new(),
            api_version,
            json: None,
        }
    }
}

fn validate_complete_collection<T>(
    collection: &WireList<T>,
    resource: &str,
) -> Result<(), DashboardClientError> {
    if collection
        .count
        .is_some_and(|count| count != collection.value.len() as u64)
    {
        return Err(DashboardClientError::new(
            DashboardClientErrorKind::UnexpectedResponse,
            format!("{resource} count does not match its contents"),
        ));
    }
    Ok(())
}

#[async_trait]
impl DashboardClient for AzureDashboardClient {
    fn api_version(&self) -> ApiVersion {
        self.api
    }

    fn collection_base(&self) -> &str {
        &self.collection_base
    }

    fn deadline(&self) -> RequestDeadline {
        RequestDeadline::new(self.operation_budget)
    }

    async fn get_project(
        &self,
        project: &str,
        deadline: RequestDeadline,
    ) -> Result<ProjectRecord, DashboardClientError> {
        let segments = vec![
            "_apis".to_string(),
            "projects".to_string(),
            text_segment(project, "project")?,
        ];
        let dispatch = self.dispatch("get_project", Method::GET, segments, self.api.major_minor());
        self.http
            .read::<WireProject>(&dispatch, deadline)
            .await
            .map(project_record)
    }

    async fn list_teams(
        &self,
        project_id: &str,
        top: u32,
        skip: u32,
        deadline: RequestDeadline,
    ) -> Result<Vec<TeamRecord>, DashboardClientError> {
        // Core teams are addressed through the projects collection, not under
        // the project root: `_apis/projects/{project}/teams`.
        let segments = vec![
            "_apis".to_string(),
            "projects".to_string(),
            guid(project_id, "project_id")?,
            "teams".to_string(),
        ];
        let mut dispatch =
            self.dispatch("list_teams", Method::GET, segments, self.api.major_minor());
        dispatch.query = vec![("$top", top.to_string()), ("$skip", skip.to_string())];
        let list: WireList<WireTeam> = self.http.read(&dispatch, deadline).await?;
        validate_complete_collection(&list, "team page")?;
        Ok(list.value.into_iter().map(team_record).collect())
    }

    async fn get_team(
        &self,
        project_id: &str,
        team_id: &str,
        deadline: RequestDeadline,
    ) -> Result<TeamRecord, DashboardClientError> {
        let segments = vec![
            "_apis".to_string(),
            "projects".to_string(),
            guid(project_id, "project_id")?,
            "teams".to_string(),
            guid(team_id, "team_id")?,
        ];
        let dispatch = self.dispatch("get_team", Method::GET, segments, self.api.major_minor());
        self.http
            .read::<WireTeam>(&dispatch, deadline)
            .await
            .map(team_record)
    }

    async fn list_dashboards(
        &self,
        project_id: &str,
        deadline: RequestDeadline,
    ) -> Result<Vec<DashboardRecord>, DashboardClientError> {
        let scope = DashboardScope::project(project_id);
        let segments = Self::dashboard_segments(&scope, None)?;
        let dispatch = self.dispatch(
            "list_dashboards",
            Method::GET,
            segments,
            self.api.dashboards(),
        );
        let list = self.http.read(&dispatch, deadline).await?;
        validate_complete_collection(&list, "dashboard directory")?;
        Ok(list.value.into_iter().map(dashboard_record).collect())
    }

    async fn get_dashboard(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        deadline: RequestDeadline,
    ) -> Result<DashboardRecord, DashboardClientError> {
        let segments = Self::dashboard_segments(scope, Some(dashboard_id))?;
        let dispatch = self.dispatch(
            "get_dashboard",
            Method::GET,
            segments,
            self.api.dashboards(),
        );
        let mut dashboard: WireDashboard = self.http.read(&dispatch, deadline).await?;
        self.normalize_dashboard(&mut dashboard)?;
        Ok(dashboard_record(dashboard))
    }

    async fn create_dashboard(
        &self,
        scope: &DashboardScope,
        request: &CreateDashboardRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<DashboardRecord>, DashboardClientError> {
        let segments = Self::dashboard_segments(scope, None)?;
        let mut dispatch = self.dispatch(
            "create_dashboard",
            Method::POST,
            segments,
            self.api.dashboards(),
        );
        dispatch.json = Some(json(
            &DashboardCreateBody::new(scope, request),
            "create_dashboard",
        )?);
        let mutation = self.http.write(&dispatch, deadline).await?;
        Ok(self.dashboard_mutation(mutation))
    }

    async fn replace_dashboard_metadata(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        request: &UpdateDashboardMetadataRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<DashboardRecord>, DashboardClientError> {
        let segments = Self::dashboard_segments(scope, Some(dashboard_id))?;
        let mut dispatch = self.dispatch(
            "replace_dashboard_metadata",
            Method::PUT,
            segments,
            self.api.dashboards(),
        );
        dispatch.json = Some(json(
            &DashboardReplaceBody::from_request(request)?,
            "replace_dashboard_metadata",
        )?);
        let mutation = self.http.write(&dispatch, deadline).await?;
        Ok(self.dashboard_mutation(mutation))
    }

    async fn delete_dashboard(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        deadline: RequestDeadline,
    ) -> Result<(), DashboardClientError> {
        let segments = Self::dashboard_segments(scope, Some(dashboard_id))?;
        let dispatch = self.dispatch(
            "delete_dashboard",
            Method::DELETE,
            segments,
            self.api.dashboards(),
        );
        self.http.write_no_content(&dispatch, deadline).await
    }

    async fn get_widgets(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        deadline: RequestDeadline,
    ) -> Result<Vec<WidgetRecord>, DashboardClientError> {
        let segments = Self::widget_segments(scope, dashboard_id, None)?;
        let dispatch = self.dispatch("get_widgets", Method::GET, segments, self.api.widgets());
        let mut list: WireList<WireWidget> = self.http.read(&dispatch, deadline).await?;
        validate_complete_collection(&list, "widget collection")?;
        for widget in list.value.iter_mut() {
            self.normalize_widget(widget)?;
        }
        Ok(list.value.into_iter().map(widget_record).collect())
    }

    async fn get_widget(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        widget_id: &str,
        deadline: RequestDeadline,
    ) -> Result<WidgetRecord, DashboardClientError> {
        let segments = Self::widget_segments(scope, dashboard_id, Some(widget_id))?;
        let dispatch = self.dispatch("get_widget", Method::GET, segments, self.api.widgets());
        let mut widget: WireWidget = self.http.read(&dispatch, deadline).await?;
        self.normalize_widget(&mut widget)?;
        Ok(widget_record(widget))
    }

    async fn create_widget(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        request: &AddWidgetRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<WidgetRecord>, DashboardClientError> {
        let segments = Self::widget_segments(scope, dashboard_id, None)?;
        let wire_position = self.to_wire_position(request.position)?;
        let mut dispatch =
            self.dispatch("create_widget", Method::POST, segments, self.api.widgets());
        dispatch.json = Some(json(
            &WidgetCreateBody::from_request(request, wire_position),
            "create_widget",
        )?);
        let mutation = self.http.write(&dispatch, deadline).await?;
        Ok(self.widget_mutation(mutation))
    }

    async fn patch_widget(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        widget_id: &str,
        request: &UpdateWidgetRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<WidgetRecord>, DashboardClientError> {
        let segments = Self::widget_segments(scope, dashboard_id, Some(widget_id))?;
        let mut dispatch =
            self.dispatch("patch_widget", Method::PATCH, segments, self.api.widgets());
        let position = self.to_wire_position(request.position)?;
        dispatch.json = Some(patch_body(widget_id, request, position)?);
        let mutation = self.http.write(&dispatch, deadline).await?;
        Ok(self.widget_mutation(mutation))
    }

    async fn delete_widget(
        &self,
        scope: &DashboardScope,
        dashboard_id: &str,
        widget_id: &str,
        deadline: RequestDeadline,
    ) -> Result<(), DashboardClientError> {
        let segments = Self::widget_segments(scope, dashboard_id, Some(widget_id))?;
        let dispatch = self.dispatch(
            "delete_widget",
            Method::DELETE,
            segments,
            self.api.widgets(),
        );
        self.http.write_no_content(&dispatch, deadline).await
    }

    async fn get_widget_types(
        &self,
        project_id: &str,
        deadline: RequestDeadline,
    ) -> Result<Vec<WidgetCatalogEntry>, DashboardClientError> {
        let segments = Self::project_segments(project_id, &["_apis", "dashboard", "widgettypes"])?;
        let mut dispatch = self.dispatch(
            "get_widget_types",
            Method::GET,
            segments,
            self.api.widget_types(),
        );
        // Catalog scope, not dashboard scope: `WidgetScope` has no `project`
        // value and means something different from `DashboardScope`.
        dispatch.query = vec![("$scope", "project_Team".to_string())];
        let catalog: WireWidgetTypes = self.http.read(&dispatch, deadline).await?;
        Ok(catalog
            .widget_types
            .into_iter()
            .map(widget_catalog_entry)
            .collect())
    }
}

/// REST body for `POST .../dashboards`.
#[derive(serde::Serialize)]
struct DashboardCreateBody {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(rename = "refreshInterval")]
    refresh_interval: i64,
    #[serde(rename = "dashboardScope")]
    dashboard_scope: &'static str,
}

impl DashboardCreateBody {
    fn new(scope: &DashboardScope, request: &CreateDashboardRequest) -> Self {
        Self {
            name: request.name.clone(),
            description: request.description.clone(),
            refresh_interval: request.refresh_interval_minutes,
            dashboard_scope: match scope {
                DashboardScope::Project { .. } => DASHBOARD_SCOPE_PROJECT,
                DashboardScope::Team { .. } => DASHBOARD_SCOPE_TEAM,
            },
        }
    }
}

/// REST body for `PUT .../dashboards/{id}`. Layout is structurally impossible
/// to include because metadata replacement must preserve widgets.
#[derive(serde::Serialize)]
struct DashboardReplaceBody {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(rename = "refreshInterval")]
    refresh_interval: i64,
    #[serde(rename = "dashboardScope", skip_serializing_if = "Option::is_none")]
    dashboard_scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<i64>,
    #[serde(rename = "ownerId", skip_serializing_if = "Option::is_none")]
    owner_id: Option<String>,
    #[serde(rename = "groupId", skip_serializing_if = "Option::is_none")]
    group_id: Option<String>,
    #[serde(rename = "eTag", skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
}

impl DashboardReplaceBody {
    fn from_request(
        request: &UpdateDashboardMetadataRequest,
    ) -> Result<Self, DashboardClientError> {
        let refresh_interval = request.refresh_interval_minutes.ok_or_else(|| {
            DashboardClientError::new(
                DashboardClientErrorKind::UnsupportedOperation,
                "replacing dashboard metadata requires an observed or explicit refresh interval",
            )
        })?;
        Ok(Self {
            name: request.name.clone(),
            description: request.description.clone(),
            refresh_interval,
            dashboard_scope: request
                .scope_kind
                .as_ref()
                .map(|scope_kind| scope_kind.rest_value().to_string()),
            position: request.position,
            owner_id: request.owner_id.clone(),
            group_id: request.team_id.clone(),
            etag: request.expected_revision.clone(),
        })
    }
}

/// REST body for `POST .../dashboards/{id}/widgets`.
#[derive(serde::Serialize)]
struct WidgetCreateBody {
    name: String,
    #[serde(rename = "contributionId")]
    contribution_id: String,
    position: WirePosition,
    size: WireSize,
    #[serde(skip_serializing_if = "Option::is_none")]
    settings: Option<String>,
    #[serde(rename = "settingsVersion", skip_serializing_if = "Option::is_none")]
    settings_version: Option<WireSettingsVersion>,
}

impl WidgetCreateBody {
    fn from_request(request: &AddWidgetRequest, position: WirePosition) -> Self {
        Self {
            name: request.name.clone(),
            contribution_id: request.contribution_id.clone(),
            position,
            size: WireSize {
                row_span: request.size.rows,
                column_span: request.size.columns,
            },
            settings: request.settings.clone(),
            settings_version: request.settings_version.map(|version| WireSettingsVersion {
                major: version.major,
                minor: version.minor,
                patch: version.patch,
            }),
        }
    }
}

/// REST body for `PATCH .../widgets/{id}`. The adapter adds the widget ID and
/// the nested dashboard revision; the operation supplies observed identity.
#[derive(serde::Serialize)]
struct WidgetPatchBody<'a> {
    id: &'a str,
    #[serde(rename = "eTag", skip_serializing_if = "Option::is_none")]
    etag: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dashboard: Option<WireDashboardRef>,
    name: &'a str,
    #[serde(rename = "contributionId")]
    contribution_id: &'a str,
    position: WirePosition,
    size: WireSize,
    #[serde(skip_serializing_if = "Option::is_none")]
    settings: Option<&'a str>,
    #[serde(rename = "settingsVersion", skip_serializing_if = "Option::is_none")]
    settings_version: Option<WireSettingsVersion>,
}

/// Build the PATCH body from a semantic port request plus adapter-owned
/// addressing facts. Server rejects a partial widget, so observed identity is
/// always included with requested changes.
fn patch_body(
    widget_id: &str,
    patch: &UpdateWidgetRequest,
    position: WirePosition,
) -> Result<serde_json::Value, DashboardClientError> {
    let body = WidgetPatchBody {
        id: widget_id,
        etag: patch.expected_revision.as_deref(),
        dashboard: patch
            .dashboard_revision
            .clone()
            .map(|etag| WireDashboardRef { etag: Some(etag) }),
        name: &patch.name,
        contribution_id: &patch.contribution_id,
        position,
        size: WireSize {
            row_span: patch.size.rows,
            column_span: patch.size.columns,
        },
        settings: patch.settings.as_deref(),
        settings_version: patch.settings_version.map(|version| WireSettingsVersion {
            major: version.major,
            minor: version.minor,
            patch: version.patch,
        }),
    };
    json(&body, "patch_widget")
}

fn json<T: serde::Serialize>(
    body: &T,
    context: &'static str,
) -> Result<serde_json::Value, DashboardClientError> {
    serde_json::to_value(body).map_err(|_| {
        DashboardClientError::new(
            DashboardClientErrorKind::InvalidArgument,
            format!("{context}: the request body cannot be serialized"),
        )
    })
}

/// Validate a GUID used as a path segment. Nil GUIDs cannot address an object
/// and are rejected before a request is built.
fn guid(value: &str, field: &'static str) -> Result<String, DashboardClientError> {
    if !is_guid(value) || is_nil_guid(value) {
        return Err(DashboardClientError::new(
            DashboardClientErrorKind::InvalidArgument,
            format!("{field} must be a non-nil GUID"),
        ));
    }
    Ok(value.to_ascii_lowercase())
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

/// Validate a project name or ID used as a path segment.
fn text_segment(value: &str, field: &'static str) -> Result<String, DashboardClientError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(DashboardClientError::new(
            DashboardClientErrorKind::InvalidArgument,
            format!("{field} must be a non-empty name or ID"),
        ));
    }
    Ok(trimmed.to_string())
}

/// The base every path is appended to: the endpoint, plus the organization when
/// the endpoint carries no collection segment (same rule as the SDK client).
fn collection_base(
    endpoint: &Url,
    organization: Option<&str>,
    has_collection: bool,
) -> Result<Url, DashboardClientError> {
    let has_organization_segment = organization.is_some_and(|organization| {
        endpoint
            .path_segments()
            .and_then(|mut segments| segments.next())
            .is_some_and(|segment| segment.eq_ignore_ascii_case(organization.trim()))
    });
    let organization_is_in_legacy_host = endpoint.host_str().is_some_and(is_legacy_cloud_host);
    let mut base = endpoint.clone();
    {
        let mut segments = base.path_segments_mut().map_err(|_| {
            DashboardClientError::new(
                DashboardClientErrorKind::ConfigurationError,
                "the dashboard endpoint cannot accept path segments",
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

/// `true` when the endpoint already names a collection (on-prem TFS style).
fn has_collection_segment(endpoint: &Url) -> bool {
    let path = endpoint.path().to_lowercase();
    path.contains("/tfs/") || path.contains("/defaultcollection")
}

/// Profile default when no version is configured: cloud speaks 7.1, a server
/// speaks 6.0 unless the operator says otherwise.
fn default_api_version(endpoint: &Url) -> ApiVersion {
    match endpoint.host_str() {
        Some(host) if is_cloud_host(host) => ApiVersion::V7_1,
        _ => ApiVersion::V6_0,
    }
}

fn is_cloud_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("dev.azure.com") || is_legacy_cloud_host(host)
}

fn is_legacy_cloud_host(host: &str) -> bool {
    host.to_ascii_lowercase().ends_with(".visualstudio.com")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_versions_carry_the_documented_preview_suffixes() {
        assert_eq!(ApiVersion::V6_0.dashboards(), "6.0-preview.3");
        assert_eq!(ApiVersion::V7_0.widgets(), "7.0-preview.2");
        assert_eq!(ApiVersion::V7_1.widget_types(), "7.1-preview.1");
        assert_eq!(ApiVersion::V7_1.major_minor(), "7.1");
    }

    #[test]
    fn api_version_parsing_accepts_suffixed_values() {
        assert_eq!(ApiVersion::parse("6.0"), Some(ApiVersion::V6_0));
        assert_eq!(ApiVersion::parse("7.1-preview.3"), Some(ApiVersion::V7_1));
        assert_eq!(ApiVersion::parse(" 7.0 "), Some(ApiVersion::V7_0));
        assert_eq!(ApiVersion::parse("5.0"), None);
        assert_eq!(ApiVersion::parse(""), None);
    }

    #[test]
    fn default_profile_depends_on_the_cloud_host() {
        let cloud = Url::parse("https://dev.azure.com").expect("url");
        let legacy = Url::parse("https://demo.visualstudio.com").expect("url");
        let server = Url::parse("https://tfs.example.com/tfs/DefaultCollection").expect("url");
        assert_eq!(default_api_version(&cloud), ApiVersion::V7_1);
        assert_eq!(default_api_version(&legacy), ApiVersion::V7_1);
        assert_eq!(default_api_version(&server), ApiVersion::V6_0);
    }

    #[test]
    fn legacy_cloud_host_does_not_get_an_organization_path_segment() {
        let endpoint = Url::parse("https://demo.visualstudio.com").expect("url");

        let base = collection_base(&endpoint, Some("demo"), false).expect("collection base");

        assert_eq!(base.as_str(), "https://demo.visualstudio.com/");
    }

    #[test]
    fn guid_validation_rejects_nil_and_short_values() {
        assert!(guid("10000000-0000-4000-8000-000000000002", "id").is_ok());
        assert!(guid("00000000-0000-0000-0000-000000000000", "id").is_err());
        assert!(guid("10000000", "id").is_err());
        assert!(guid("../../_apis", "id").is_err());
        assert_eq!(
            guid("AAAAAAAA-0000-4000-8000-000000000002", "id").expect("guid"),
            "aaaaaaaa-0000-4000-8000-000000000002"
        );
    }

    #[test]
    fn scope_segments_put_the_team_after_the_project() {
        let project = DashboardScope::project("10000000-0000-4000-8000-000000000001");
        assert_eq!(
            project.segments().expect("segments"),
            vec!["10000000-0000-4000-8000-000000000001"]
        );
        let team = DashboardScope::team(
            "10000000-0000-4000-8000-000000000001",
            "10000000-0000-4000-8000-000000000004",
        );
        assert_eq!(team.segments().expect("segments").len(), 2);
        assert_eq!(team.team_id(), Some("10000000-0000-4000-8000-000000000004"));
        assert_eq!(project.team_id(), None);
    }

    #[test]
    fn response_models_normalize_rest_scope_revision_refresh_and_widgets() {
        let wire: WireDashboard = serde_json::from_str(
            r#"{"id":"10000000-0000-4000-8000-000000000002","name":"Build","eTag":"7","url":"https://example.invalid/_apis/dashboard/dashboards/10000000-0000-4000-8000-000000000002","dashboardScope":"project_Team","refreshInterval":10,"groupId":"10000000-0000-4000-8000-000000000004","widgets":[{"id":"10000000-0000-4000-8000-000000000003","name":"Query","eTag":"3","contributionId":"ms.example.Tile","position":{"row":1,"column":2},"size":{"rowSpan":1,"columnSpan":2}}]}"#,
        )
        .expect("wire dashboard");

        let record = dashboard_record(wire);

        assert_eq!(record.scope_kind, Some(DashboardScopeKind::Team));
        assert_eq!(
            record.team_id.as_deref(),
            Some("10000000-0000-4000-8000-000000000004")
        );
        assert_eq!(record.revision.as_deref(), Some("7"));
        assert_eq!(record.web_url, None, "a REST self URL is not a portal link");
        assert_eq!(record.refresh, Some(RefreshInterval::EveryMinutes(10)));
        let widget = record.widgets.expect("embedded widgets").remove(0);
        assert_eq!(widget.revision.as_deref(), Some("3"));
        assert_eq!(widget.position, Some(GridPosition { row: 1, column: 2 }));
        assert_eq!(
            widget.size,
            Some(WidgetSize {
                rows: 1,
                columns: 2
            })
        );
    }

    #[test]
    fn dashboard_client_config_debug_redacts_pat() {
        let config = DashboardClientConfig::new("https://dev.azure.com", "fixture-secret-pat");

        let debug = format!("{config:?}");
        assert!(debug.contains("pat: \"[REDACTED]\""));
        assert!(!debug.contains("fixture-secret-pat"));
    }

    #[test]
    fn personal_access_token_is_a_redacted_secret_type() {
        let token = PersonalAccessToken::new("fixture-secret-pat");

        let debug = format!("{token:?}");
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains("fixture-secret-pat"));
    }

    #[test]
    fn an_unsupported_api_version_fails_at_construction() {
        let config = DashboardClientConfig {
            api_version: Some("5.0".into()),
            ..DashboardClientConfig::new("https://dev.azure.com", "pat")
        };
        let error = AzureDashboardClient::new(config).expect_err("must reject 5.0");
        assert_eq!(
            error.kind(),
            DashboardClientErrorKind::UnsupportedApiVersion
        );
        assert_eq!(error.reason(), "unsupported_api_version");
    }

    #[test]
    fn a_plain_http_endpoint_outside_loopback_is_rejected() {
        let config =
            DashboardClientConfig::new("http://tfs.example.com/tfs/DefaultCollection", "pat");
        let error = AzureDashboardClient::new(config).expect_err("must reject plain http");
        assert_eq!(error.kind(), DashboardClientErrorKind::ConfigurationError);
    }

    #[test]
    fn an_endpoint_with_a_query_is_rejected() {
        let config =
            DashboardClientConfig::new("https://dev.azure.com/demo?api-version=7.1", "pat");
        let error = AzureDashboardClient::new(config).expect_err("must reject query");
        assert_eq!(error.kind(), DashboardClientErrorKind::ConfigurationError);
    }

    #[test]
    fn write_outcome_tokens_match_the_published_contract() {
        assert_eq!(WriteOutcome::NotApplied.as_str(), "not_applied");
        assert_eq!(WriteOutcome::Unknown.as_str(), "unknown");
        assert_eq!(WriteOutcome::Applied.as_str(), "applied");
    }
}
