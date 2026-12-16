//! Domain contract for the dashboard surface.
//!
//! These types are the shared vocabulary of the CLI and the MCP tools. They are
//! independent of both `rmcp` and the wire DTOs in `azure_devops_client`: the
//! wire keeps upstream property names, this module keeps the published ones.
//!
//! The published behavior is documented in `docs/dashboard-crud-design.md`;
//! REST response fixtures and their provenance live under the client tests.

use std::fmt;
use std::marker::PhantomData;

use azure_devops_client::dashboard::{
    DashboardClientError, DashboardClientErrorKind, DashboardRecord, Explicit, GridPosition,
    RefreshInterval, WidgetCatalogEntry, WidgetRecord, WidgetSize,
};
use rmcp::schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Override the schema of an optional input field with its non-null value
/// shape. The Rust field remains `Option<T>` so omission keeps its meaning.
pub(crate) struct NonNullableSchema<T>(PhantomData<T>);

impl<T: JsonSchema> JsonSchema for NonNullableSchema<T> {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> std::borrow::Cow<'static, str> {
        format!("NonNullable_{}", T::schema_name()).into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        format!("NonNullableSchema<{}>", T::schema_id()).into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        T::json_schema(generator)
    }

    fn _schemars_private_is_option() -> bool {
        true
    }
}

fn require_nonempty_object(schema: &mut Schema) {
    schema.insert("minProperties".to_string(), 1.into());
}

fn require_team_scope_for_team_id(schema: &mut Schema) {
    schema.insert(
        "allOf".to_string(),
        serde_json::json!([{
            "if": { "required": ["team_id"] },
            "then": {
                "required": ["scope_kind"],
                "properties": { "scope_kind": { "const": "team" } }
            }
        }]),
    );
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Stable failure tokens shared by the CLI envelope and the MCP result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DashboardReason {
    /// A field or flag the local contract rejects.
    InvalidInput,
    /// Endpoint, credential or settings-file problem.
    ConfigurationError,
    /// The token was rejected.
    Unauthenticated,
    /// The token is valid but not allowed here.
    AccessDenied,
    /// The object is not visible in the addressed scope.
    NotFound,
    /// The object does not belong to the scope the caller asked for.
    ScopeUnverified,
    /// The caller must repeat the exact observed name.
    ConfirmationRequired,
    /// A revision the write was based on is no longer current.
    RevisionConflict,
    /// The object reports no revision, so it cannot be edited safely.
    RevisionUnavailable,
    /// The requested grid cells are occupied.
    LayoutConflict,
    /// The catalog does not offer the widget type.
    WidgetTypeUnavailable,
    /// The existing settings shape or profile is not confirmed.
    UnsupportedConfiguration,
    /// The configured REST profile is not one this build speaks.
    UnsupportedApiVersion,
    /// The profile cannot support the operation safely.
    UnsupportedOperation,
    /// Azure DevOps rejected the request.
    UpstreamRejected,
    /// Azure DevOps is unreachable or failing.
    UpstreamUnavailable,
    /// Azure DevOps asked the caller to slow down.
    Throttled,
    /// The upstream response is larger than supported.
    ResponseTooLarge,
    /// The write may or may not have been applied.
    WriteOutcomeUnknown,
    /// The write was applied but Azure DevOps did not describe the result.
    WriteResultUnavailable,
}

impl DashboardReason {
    /// The token as it appears on the wire result.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::ConfigurationError => "configuration_error",
            Self::Unauthenticated => "unauthenticated",
            Self::AccessDenied => "access_denied",
            Self::NotFound => "not_found",
            Self::ScopeUnverified => "scope_unverified",
            Self::ConfirmationRequired => "confirmation_required",
            Self::RevisionConflict => "revision_conflict",
            Self::RevisionUnavailable => "revision_unavailable",
            Self::LayoutConflict => "layout_conflict",
            Self::WidgetTypeUnavailable => "widget_type_unavailable",
            Self::UnsupportedConfiguration => "unsupported_configuration",
            Self::UnsupportedApiVersion => "unsupported_api_version",
            Self::UnsupportedOperation => "unsupported_operation",
            Self::UpstreamRejected => "upstream_rejected",
            Self::UpstreamUnavailable => "upstream_unavailable",
            Self::Throttled => "throttled",
            Self::ResponseTooLarge => "response_too_large",
            Self::WriteOutcomeUnknown => "write_outcome_unknown",
            Self::WriteResultUnavailable => "write_result_unavailable",
        }
    }

    /// The next step a caller can act on.
    pub fn hint(self) -> &'static str {
        match self {
            Self::InvalidInput => "Correct the named field or flag and retry.",
            Self::ConfigurationError => {
                "Check the endpoint, the personal access token and the CA settings."
            }
            Self::Unauthenticated => {
                "Check that the personal access token is valid and carries the dashboard scope. On Azure DevOps Server the scope is labelled \"Team Dashboard\": \"Read\" to list and read, \"Read & manage\" to write. TFS answers 401 with an empty body when the scope is missing, even though work item reads still work."
            }
            Self::AccessDenied => {
                "Check the token's permissions on the target scope: Dashboard read (vso.dashboards), Dashboard write (vso.dashboards_manage), Core project and team read."
            }
            Self::NotFound => {
                "Read the dashboard list in the intended project; Azure DevOps may hide objects you cannot see."
            }
            Self::ScopeUnverified => {
                "Read the object again in the intended project or team scope before writing."
            }
            Self::ConfirmationRequired => {
                "Pass the exact name of the observed object together with its observed revision."
            }
            Self::RevisionConflict => {
                "Read the object again and review the intended change before retrying."
            }
            Self::RevisionUnavailable => {
                "Use the web interface when the object reports no revision."
            }
            Self::LayoutConflict => "Read the grid again and choose a free position.",
            Self::WidgetTypeUnavailable => {
                "Read the widget catalog again and pick a type it reports as available."
            }
            Self::UnsupportedConfiguration => {
                "Read the widget settings and use a configuration mode this build supports."
            }
            Self::UnsupportedApiVersion => {
                "Set ADO_API_VERSION to 6.0, 7.0 or 7.1 to match the target server."
            }
            Self::UnsupportedOperation => {
                "This profile does not support the operation safely; use the web interface."
            }
            Self::UpstreamRejected => "Fix the value Azure DevOps rejected and retry the request.",
            Self::UpstreamUnavailable => "Retry the read after the server recovers.",
            Self::Throttled => "Wait for the retry window before the next request.",
            Self::ResponseTooLarge => "Narrow the request so the response is smaller.",
            Self::WriteOutcomeUnknown => {
                "Read the target scope and look for the change before writing again."
            }
            Self::WriteResultUnavailable => "Read the object by ID to confirm the stored state.",
        }
    }
}

/// Whether a failed write was stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DashboardWriteOutcome {
    /// The server answered, so nothing was applied.
    NotApplied,
    /// The request may or may not have been applied.
    Unknown,
    /// Azure DevOps confirmed the change.
    Applied,
}

impl DashboardWriteOutcome {
    /// The token as it appears on the wire result.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotApplied => "not_applied",
            Self::Unknown => "unknown",
            Self::Applied => "applied",
        }
    }
}

impl From<azure_devops_client::dashboard::WriteOutcome> for DashboardWriteOutcome {
    fn from(outcome: azure_devops_client::dashboard::WriteOutcome) -> Self {
        match outcome {
            azure_devops_client::dashboard::WriteOutcome::NotApplied => Self::NotApplied,
            azure_devops_client::dashboard::WriteOutcome::Unknown => Self::Unknown,
            azure_devops_client::dashboard::WriteOutcome::Applied => Self::Applied,
        }
    }
}

/// A classified dashboard failure with a stable token, a readable detail, a
/// next step and, for writes, what is known about the outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DashboardError {
    pub reason: DashboardReason,
    pub detail: String,
    pub hint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write_outcome: Option<DashboardWriteOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u64>,
}

impl DashboardError {
    /// Build an error from a reason and a detail, filling the hint from the
    /// reason table.
    pub fn new(reason: DashboardReason, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
            hint: reason.hint().to_string(),
            write_outcome: None,
            retry_after_seconds: None,
        }
    }

    /// A field or flag the local contract rejects.
    pub fn invalid_input(field: &str, detail: impl fmt::Display) -> Self {
        Self::new(DashboardReason::InvalidInput, format!("{field}: {detail}"))
    }

    /// The object does not belong to the addressed scope.
    pub fn scope_unverified(detail: impl Into<String>) -> Self {
        Self::new(DashboardReason::ScopeUnverified, detail)
    }

    /// Attach the known write outcome.
    pub fn with_write_outcome(mut self, outcome: DashboardWriteOutcome) -> Self {
        self.write_outcome = Some(outcome);
        self
    }

    /// Replace the hint when a more specific next step is known.
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }
}

impl fmt::Display for DashboardError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.reason.as_str(), self.detail)
    }
}

impl std::error::Error for DashboardError {}

impl From<DashboardClientError> for DashboardError {
    fn from(error: DashboardClientError) -> Self {
        let reason = match error.kind() {
            DashboardClientErrorKind::InvalidArgument => DashboardReason::InvalidInput,
            DashboardClientErrorKind::ConfigurationError => DashboardReason::ConfigurationError,
            DashboardClientErrorKind::UnsupportedApiVersion => {
                DashboardReason::UnsupportedApiVersion
            }
            DashboardClientErrorKind::UnsupportedOperation => DashboardReason::UnsupportedOperation,
            DashboardClientErrorKind::NotFound => DashboardReason::NotFound,
            DashboardClientErrorKind::Unauthenticated => DashboardReason::Unauthenticated,
            DashboardClientErrorKind::AccessDenied => DashboardReason::AccessDenied,
            DashboardClientErrorKind::Conflict => DashboardReason::RevisionConflict,
            DashboardClientErrorKind::Throttled => DashboardReason::Throttled,
            DashboardClientErrorKind::Redirect => DashboardReason::ConfigurationError,
            DashboardClientErrorKind::UpstreamRejected
            | DashboardClientErrorKind::UnexpectedResponse => DashboardReason::UpstreamRejected,
            DashboardClientErrorKind::UpstreamUnavailable
            | DashboardClientErrorKind::Timeout
            | DashboardClientErrorKind::Transport
            | DashboardClientErrorKind::DeadlineExceeded => DashboardReason::UpstreamUnavailable,
            DashboardClientErrorKind::ResponseTooLarge => DashboardReason::ResponseTooLarge,
            DashboardClientErrorKind::WriteOutcomeUnknown => DashboardReason::WriteOutcomeUnknown,
        };
        let mut mapped = Self::new(reason, error.detail().to_string());
        mapped.write_outcome = error.write_outcome().map(DashboardWriteOutcome::from);
        mapped.retry_after_seconds = error.retry_after().map(|value| value.as_secs());
        mapped
    }
}

// ---------------------------------------------------------------------------
// Identity, scope and references
// ---------------------------------------------------------------------------

/// Where a dashboard lives. The scope is always explicit: a default project may
/// be suggested to a user, never applied silently.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Scope {
    /// A project dashboard.
    Project {
        /// Canonical project GUID.
        #[schemars(regex(
            pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
        ))]
        project_id: String,
    },
    /// A team dashboard inside a project.
    Team {
        /// Canonical project GUID.
        #[schemars(regex(
            pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
        ))]
        project_id: String,
        /// Canonical team GUID.
        #[schemars(regex(
            pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
        ))]
        team_id: String,
    },
}

impl Scope {
    /// A project-scoped reference.
    pub fn project(project_id: impl Into<String>) -> Self {
        Self::Project {
            project_id: project_id.into(),
        }
    }

    /// A team-scoped reference.
    pub fn team(project_id: impl Into<String>, team_id: impl Into<String>) -> Self {
        Self::Team {
            project_id: project_id.into(),
            team_id: team_id.into(),
        }
    }

    /// The `kind` discriminator as it appears on the wire.
    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Project { .. } => "project",
            Self::Team { .. } => "team",
        }
    }

    /// The owning project GUID.
    pub fn project_id(&self) -> &str {
        match self {
            Self::Project { project_id } | Self::Team { project_id, .. } => project_id,
        }
    }

    /// The owning team GUID, when this is a team scope.
    pub fn team_id(&self) -> Option<&str> {
        match self {
            Self::Project { .. } => None,
            Self::Team { team_id, .. } => Some(team_id),
        }
    }

    /// Lowercase every GUID and reject anything that is not a non-nil GUID.
    pub fn canonical(self) -> Result<Self, DashboardError> {
        match self {
            Self::Project { project_id } => Ok(Self::Project {
                project_id: canonical_guid(&project_id, "project_id")?,
            }),
            Self::Team {
                project_id,
                team_id,
            } => Ok(Self::Team {
                project_id: canonical_guid(&project_id, "project_id")?,
                team_id: canonical_guid(&team_id, "team_id")?,
            }),
        }
    }

    /// The client-side scope value.
    pub fn to_client(&self) -> azure_devops_client::dashboard::DashboardScope {
        match self {
            Self::Project { project_id } => {
                azure_devops_client::dashboard::DashboardScope::project(project_id)
            }
            Self::Team {
                project_id,
                team_id,
            } => azure_devops_client::dashboard::DashboardScope::team(project_id, team_id),
        }
    }
}

/// A dashboard identified inside its scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DashboardRef {
    pub scope: Scope,
    pub dashboard_id: String,
}

/// A widget identified inside its dashboard and scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WidgetRef {
    pub scope: Scope,
    pub dashboard_id: String,
    pub widget_id: String,
}

/// A project as the Core API reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectRef {
    pub id: String,
    pub name: String,
}

/// A team as the Core API reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TeamSummary {
    pub id: String,
    pub name: String,
}

/// Lowercase a GUID and reject a nil or malformed value.
pub fn canonical_guid(value: &str, field: &str) -> Result<String, DashboardError> {
    let trimmed = value.trim();
    if !is_guid(trimmed) || is_nil_guid(trimmed) {
        return Err(DashboardError::invalid_input(
            field,
            "must be a non-nil GUID in 8-4-4-4-12 form",
        ));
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

// ---------------------------------------------------------------------------
// Paging
// ---------------------------------------------------------------------------

/// Validated page window. Paging is over the currently visible list, so pages
/// may shift when someone else changes the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageInput {
    pub offset: usize,
    pub limit: usize,
}

impl PageInput {
    /// Default page size.
    pub const DEFAULT_LIMIT: usize = 25;
    /// Largest page this surface returns.
    pub const MAX_LIMIT: usize = 100;
    /// Largest offset this surface accepts.
    pub const MAX_OFFSET: usize = 1_000_000;

    /// Validate the caller's window, filling the default page size.
    pub fn from_options(offset: Option<u32>, limit: Option<u32>) -> Result<Self, DashboardError> {
        let offset = offset.unwrap_or(0) as usize;
        let limit = limit.unwrap_or(Self::DEFAULT_LIMIT as u32) as usize;
        if offset > Self::MAX_OFFSET {
            return Err(DashboardError::invalid_input(
                "offset",
                format!("must be at most {}", Self::MAX_OFFSET),
            ));
        }
        if limit == 0 || limit > Self::MAX_LIMIT {
            return Err(DashboardError::invalid_input(
                "limit",
                format!("must be between 1 and {}", Self::MAX_LIMIT),
            ));
        }
        Ok(Self { offset, limit })
    }

    /// Slice a fully materialized list and compute the continuation.
    pub fn page<T: Clone>(
        self,
        items: Vec<T>,
        total: Option<usize>,
    ) -> Result<Page<T>, DashboardError> {
        let start = self.offset.min(items.len());
        let end = start.saturating_add(self.limit).min(items.len());
        let next_offset = if end < items.len() {
            let next = end;
            if next > Self::MAX_OFFSET {
                return Err(DashboardError::new(
                    DashboardReason::ResponseTooLarge,
                    format!("the list continues past offset {next}"),
                ));
            }
            Some(next)
        } else {
            None
        };
        Ok(Page {
            items: items[start..end].to_vec(),
            offset: self.offset,
            limit: self.limit,
            next_offset,
            total,
        })
    }
}

/// One page of a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub offset: usize,
    pub limit: usize,
    /// The offset of the next page, or `null` on the last one.
    pub next_offset: Option<usize>,
    /// The size of the whole visible list, when it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<usize>,
}

impl<T> Page<T> {
    /// Turn a client-side page of wire values into a domain page.
    pub fn map<U>(self, mut map: impl FnMut(T) -> U) -> Page<U> {
        Page {
            items: self.items.into_iter().map(&mut map).collect(),
            offset: self.offset,
            limit: self.limit,
            next_offset: self.next_offset,
            total: self.total,
        }
    }
}

// ---------------------------------------------------------------------------
// Dashboards and widgets
// ---------------------------------------------------------------------------

/// Grid cell, zero-based from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Position {
    #[schemars(range(min = 0, max = 999))]
    /// Zero-based row from the top.
    pub row: i32,
    #[schemars(range(min = 0, max = 999))]
    /// Zero-based column from the left.
    pub column: i32,
}

/// Widget footprint in grid cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Size {
    #[schemars(range(min = 1, max = 1000))]
    /// Height in cells.
    pub rows: i32,
    #[schemars(range(min = 1, max = 1000))]
    /// Width in cells.
    pub columns: i32,
}

impl From<GridPosition> for Position {
    fn from(value: GridPosition) -> Self {
        Self {
            row: value.row,
            column: value.column,
        }
    }
}

impl From<Position> for GridPosition {
    fn from(value: Position) -> Self {
        Self {
            row: value.row,
            column: value.column,
        }
    }
}

impl From<WidgetSize> for Size {
    fn from(value: WidgetSize) -> Self {
        Self {
            rows: value.rows,
            columns: value.columns,
        }
    }
}

impl From<Size> for WidgetSize {
    fn from(value: Size) -> Self {
        Self {
            rows: value.rows,
            columns: value.columns,
        }
    }
}

/// Semantic version of a widget's opaque settings payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsVersion {
    #[schemars(range(min = 0, max = 2147483647))]
    pub major: i64,
    #[schemars(range(min = 0, max = 2147483647))]
    pub minor: i64,
    #[schemars(range(min = 0, max = 2147483647))]
    pub patch: i64,
}

impl SettingsVersion {
    /// Validate the signed wire fields against Azure DevOps' non-negative
    /// 32-bit settings-version components.
    pub fn validate(self) -> Result<(), DashboardError> {
        if [self.major, self.minor, self.patch]
            .into_iter()
            .any(|component| !(0..=2_147_483_647).contains(&component))
        {
            return Err(DashboardError::invalid_input(
                "settings_version",
                "major, minor and patch must be between 0 and 2147483647",
            ));
        }
        Ok(())
    }
}

/// What a dashboard looks like in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DashboardSummary {
    pub scope: Scope,
    pub dashboard_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Portal link, emitted only when upstream reported one we can verify.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
}

/// A dashboard with the metadata an editor needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Dashboard {
    pub scope: Scope,
    pub dashboard_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
    /// `refreshInterval > 0` in upstream terms. `0` means automatic refresh is
    /// off in the upstream representation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_enabled: Option<bool>,
    /// The dashboard ETag, needed for a metadata edit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Size of the whole widget collection, as reported by this read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget_count: Option<usize>,
    /// Opaque token over the full snapshot, needed for a dashboard delete.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_revision: Option<String>,
}

/// What a widget looks like in a layout page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WidgetSummary {
    pub scope: Scope,
    pub dashboard_id: String,
    pub widget_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contribution_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    /// The widget ETag, needed for an edit or a delete.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

/// A widget with its opaque configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Widget {
    pub scope: Scope,
    pub dashboard_id: String,
    pub widget_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contribution_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Opaque settings: `null` is an explicit upstream null, an absent field
    /// means "not requested or not reported".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings_version: Option<SettingsVersion>,
}

/// A configuration mode this build can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfigurationMode {
    /// Create with no settings; Azure DevOps applies its defaults.
    Default,
    /// Pass the settings payload through unchanged.
    Opaque,
}

/// One entry of the widget catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WidgetType {
    /// The global write key. Absent when the catalog only reports the
    /// deprecated `typeId`; such a type is read-only for us.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contribution_id: Option<String>,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    pub allowed_sizes: Vec<Size>,
    /// Empty when the type cannot be written through this build.
    pub configuration_modes: Vec<ConfigurationMode>,
}

/// Largest settings payload this surface accepts or returns, in UTF-8 bytes.
pub const MAX_SETTINGS_BYTES: usize = 65_536;

/// Longest dashboard or widget name this surface accepts.
pub const MAX_NAME_CHARS: usize = 128;

/// Longest description this surface accepts.
pub const MAX_DESCRIPTION_CHARS: usize = 1024;

/// Compute the opaque revision a dashboard delete is conditioned on.
///
/// Format (spec §«Удаление виджета»): `v1:` plus lowercase SHA-256 of the UTF-8
/// JSON array `[collection_base, scope_kind, project_id, team_id_or_null,
/// dashboard_id, dashboard_etag, [[widget_id, widget_etag], …]]` with the widget
/// pairs sorted by ID and no whitespace.
pub fn delete_revision_v1(
    collection_base: &str,
    scope: &Scope,
    dashboard_id: &str,
    dashboard_etag: &str,
    widgets: &[(String, String)],
) -> String {
    let mut pairs: Vec<(&str, &str)> = widgets
        .iter()
        .map(|(id, etag)| (id.as_str(), etag.as_str()))
        .collect();
    pairs.sort();
    let payload = serde_json::json!([
        collection_base,
        scope.kind_str(),
        scope.project_id(),
        scope.team_id(),
        dashboard_id,
        dashboard_etag,
        pairs,
    ]);
    let canonical = serde_json::to_string(&payload).unwrap_or_default();
    let digest = Sha256::digest(canonical.as_bytes());
    let mut token = String::with_capacity(67);
    token.push_str("v1:");
    for byte in digest {
        token.push_str(&format!("{byte:02x}"));
    }
    token
}

// ---------------------------------------------------------------------------
// Mapping from normalized client records
// ---------------------------------------------------------------------------

/// Canonical lowercase GUIDs on every identifier we publish.
fn canonical_owned(value: &str) -> String {
    value.to_ascii_lowercase()
}

/// Map a dashboard record, canonicalizing its IDs.
pub fn dashboard_from_record(scope: &Scope, record: &DashboardRecord) -> Dashboard {
    Dashboard {
        scope: scope.clone(),
        dashboard_id: canonical_owned(&record.id),
        name: record.name.clone(),
        description: record.description.clone(),
        web_url: record.web_url.clone(),
        refresh_enabled: record.refresh.and_then(RefreshInterval::is_enabled),
        revision: record.revision.clone(),
        widget_count: record.widgets.as_ref().map(Vec::len),
        delete_revision: None,
    }
}

/// Map a widget record. `settings` is included only when asked for.
pub fn widget_from_record(
    scope: &Scope,
    dashboard_id: &str,
    record: &WidgetRecord,
    include_settings: bool,
) -> Widget {
    // Three states stay three states: an absent field is omitted from the
    // result, an explicit upstream null is reported as `null`, a payload is
    // reported as a string.
    let (settings, settings_version) = if include_settings {
        (
            match &record.settings {
                Explicit::Absent => None,
                Explicit::Null => Some(None),
                Explicit::Value(value) => Some(Some(match value {
                    serde_json::Value::String(text) => text.clone(),
                    other => other.to_string(),
                })),
            },
            record.settings_version.map(|version| SettingsVersion {
                major: version.major,
                minor: version.minor,
                patch: version.patch,
            }),
        )
    } else {
        (None, None)
    };
    Widget {
        scope: scope.clone(),
        dashboard_id: canonical_owned(dashboard_id),
        widget_id: canonical_owned(&record.id),
        name: record.name.clone(),
        contribution_id: record.contribution_id.clone(),
        position: record.position.map(Position::from),
        size: record.size.map(Size::from),
        revision: record.revision.clone(),
        settings,
        settings_version,
    }
}

/// Map a widget catalog entry.
///
/// `configuration_modes` is adapter-derived: `default` and `opaque`
/// are always writable when the catalog exposes a global contribution ID, and
/// A Query Tile remains available as an opaque widget; this build does not
/// publish a typed `query_id` workflow until portal rendering is verified.
pub fn widget_type_from_record(record: &WidgetCatalogEntry) -> WidgetType {
    let writable = record.contribution_id.is_some();
    WidgetType {
        contribution_id: record.contribution_id.clone(),
        name: record.name.clone(),
        description: record.description.clone(),
        visible: record.visible,
        enabled: record.enabled,
        allowed_sizes: record
            .allowed_sizes
            .iter()
            .copied()
            .map(Size::from)
            .collect(),
        configuration_modes: if writable {
            vec![ConfigurationMode::Default, ConfigurationMode::Opaque]
        } else {
            Vec::new()
        },
    }
}

/// Order widgets by grid position and ID, with positionless widgets last.
pub fn widget_order_key(record: &WidgetRecord) -> (bool, i32, i32, String) {
    match record.position {
        Some(position) => (
            false,
            position.row,
            position.column,
            record.id.to_ascii_lowercase(),
        ),
        None => (true, 0, 0, record.id.to_ascii_lowercase()),
    }
}

// ---------------------------------------------------------------------------
// Read parameters and results
// ---------------------------------------------------------------------------

/// Which dashboards a list should include.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    /// Both project and team dashboards.
    #[default]
    All,
    /// Only project dashboards.
    Project,
    /// Only team dashboards.
    Team,
}

/// The single result shape both frontends publish.
///
/// Success is `{ok:true,data}`; failure is `{ok:false,reason,detail,hint,...}`.
/// Fields that do not apply are omitted rather than set to null, so one schema
/// covers both branches and the root stays an object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = distinguish_result_outcomes)]
pub struct DashboardToolResult<T> {
    /// `true` for a success, `false` for a refused operation.
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "T")]
    data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DashboardReason")]
    reason: Option<DashboardReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    hint: Option<String>,
    /// Present for mutations only.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DashboardWriteOutcome")]
    write_outcome: Option<DashboardWriteOutcome>,
    /// Present when Azure DevOps sent a usable `Retry-After`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    retry_after_seconds: Option<u64>,
}

fn distinguish_result_outcomes(schema: &mut Schema) {
    schema.insert(
        "oneOf".to_string(),
        serde_json::json!([
            {
                "required": ["data"],
                "properties": {
                    "ok": {"const": true},
                    "reason": false,
                    "detail": false,
                    "hint": false,
                    "write_outcome": false,
                    "retry_after_seconds": false
                }
            },
            {
                "required": ["reason", "detail", "hint"],
                "properties": {"ok": {"const": false}, "data": false}
            }
        ]),
    );
}

impl<T> DashboardToolResult<T> {
    /// A successful operation.
    pub fn success(data: T) -> Self {
        Self {
            ok: true,
            data: Some(data),
            reason: None,
            detail: None,
            hint: None,
            write_outcome: None,
            retry_after_seconds: None,
        }
    }

    /// A refused operation.
    pub fn failure(error: &DashboardError) -> Self {
        Self {
            ok: false,
            data: None,
            reason: Some(error.reason),
            detail: Some(error.detail.clone()),
            hint: Some(error.hint.clone()),
            write_outcome: error.write_outcome,
            retry_after_seconds: error.retry_after_seconds,
        }
    }
}

/// Parameters of `list_teams`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListTeamsParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Page offset, 0 by default.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 0, max = 1_000_000))]
    pub offset: Option<u32>,
    /// Page size, 25 by default, at most 100.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 1, max = 100))]
    pub limit: Option<u32>,
}

/// Result of `list_teams`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListTeamsResult {
    pub project: ProjectRef,
    pub teams: Page<TeamSummary>,
}

/// Parameters of `list_dashboards`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
#[schemars(transform = require_team_scope_for_team_id)]
pub struct ListDashboardsParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Which scopes to include; `all` by default.
    #[schemars(with = "NonNullableSchema<ScopeKind>")]
    pub scope_kind: Option<ScopeKind>,
    /// Team GUID; only valid together with `scope_kind: "team"`.
    #[schemars(
        with = "NonNullableSchema<String>",
        regex(
            pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
        )
    )]
    pub team_id: Option<String>,
    /// Case-insensitive substring of the dashboard name.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 128))]
    pub name_contains: Option<String>,
    /// Page offset, 0 by default.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 0, max = 1_000_000))]
    pub offset: Option<u32>,
    /// Page size, 25 by default, at most 100.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 1, max = 100))]
    pub limit: Option<u32>,
}

/// Result of `list_dashboards`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListDashboardsResult {
    pub project: ProjectRef,
    pub dashboards: Page<DashboardSummary>,
}

/// Parameters of `get_dashboard`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetDashboardParams {
    /// Use the dashboard scope from discovery.
    pub scope: Scope,
    /// Dashboard GUID from list_dashboards or create_dashboard.
    #[schemars(regex(
        pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
    ))]
    pub dashboard_id: String,
    /// Page offset over the widget layout, 0 by default.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 0, max = 1_000_000))]
    pub offset: Option<u32>,
    /// Page size over the widget layout, 25 by default, at most 100.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 1, max = 100))]
    pub limit: Option<u32>,
}

/// Result of `get_dashboard`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GetDashboardResult {
    pub dashboard: Dashboard,
    pub widgets: Page<WidgetSummary>,
}

/// Parameters of `list_dashboard_widget_types`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListDashboardWidgetTypesParams {
    /// Canonical project GUID.
    #[schemars(regex(
        pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
    ))]
    pub project_id: String,
    /// Case-insensitive substring of the widget type name.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 128))]
    pub search: Option<String>,
    /// Include types the catalog marks hidden or disabled; `false` by default.
    #[schemars(with = "NonNullableSchema<bool>")]
    pub include_unavailable: Option<bool>,
    /// Page offset, 0 by default.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 0, max = 1_000_000))]
    pub offset: Option<u32>,
    /// Page size, 25 by default, at most 100.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 1, max = 100))]
    pub limit: Option<u32>,
}

/// Result of `list_dashboard_widget_types`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListDashboardWidgetTypesResult {
    pub project_id: String,
    pub widget_types: Page<WidgetType>,
}

/// Parameters of `create_dashboard`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateDashboardParams {
    /// Explicit project or team scope for the new dashboard.
    pub scope: Scope,
    /// Dashboard name, 1 to 128 characters.
    #[schemars(length(min = 1, max = 128))]
    pub name: String,
    /// Description, up to 1024 characters. An empty string stores an empty one.
    #[schemars(with = "NonNullableSchema<String>", length(max = 1024))]
    pub description: Option<String>,
    /// Automatic refresh; `false` by default.
    #[schemars(with = "NonNullableSchema<bool>")]
    pub refresh_enabled: Option<bool>,
}

/// Result of `create_dashboard`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CreateDashboardResult {
    pub dashboard: Dashboard,
}

/// The metadata fields an update may change. At least one is required.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
#[schemars(transform = require_nonempty_object)]
pub struct DashboardChanges {
    /// New name, 1 to 128 characters.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 128))]
    pub name: Option<String>,
    /// New description, up to 1024 characters; an empty string clears it.
    #[schemars(with = "NonNullableSchema<String>", length(max = 1024))]
    pub description: Option<String>,
    /// Automatic refresh; `false` turns it off.
    #[schemars(with = "NonNullableSchema<bool>")]
    pub refresh_enabled: Option<bool>,
}

impl DashboardChanges {
    /// True when nothing would change.
    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.description.is_none() && self.refresh_enabled.is_none()
    }
}

/// Parameters of `update_dashboard`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateDashboardParams {
    /// Use the dashboard scope from discovery.
    pub scope: Scope,
    /// Dashboard GUID from list_dashboards or create_dashboard.
    #[schemars(regex(
        pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
    ))]
    pub dashboard_id: String,
    /// The revision the caller observed in `get_dashboard`.
    #[schemars(length(min = 1, max = 256))]
    pub expected_revision: String,
    /// Dashboard fields to change. Omitted fields keep their current values.
    pub changes: DashboardChanges,
}

/// Result of `update_dashboard`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UpdateDashboardResult {
    pub dashboard: Dashboard,
    /// `false` when the request would not have changed anything, so no write
    /// was dispatched.
    pub changed: bool,
}

/// Parameters of `delete_dashboard`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteDashboardParams {
    /// Use the dashboard scope from discovery.
    pub scope: Scope,
    /// Dashboard GUID from list_dashboards or create_dashboard.
    #[schemars(regex(
        pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
    ))]
    pub dashboard_id: String,
    /// The `delete_revision` from `get_dashboard`.
    #[schemars(length(min = 1, max = 256))]
    pub expected_delete_revision: String,
    /// The exact observed name. It fixes the target; it is not consent.
    #[schemars(length(min = 1, max = 1024))]
    pub confirm_name: String,
}

/// Result of `delete_dashboard`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DeleteDashboardResult {
    pub dashboard: DashboardRef,
    pub name: String,
    /// How many widgets the delete removed with the dashboard.
    pub observed_widget_count: usize,
    pub deleted: bool,
}

/// How settings are supplied when updating an existing widget.
///
/// A clear request is represented explicitly so the server can return a
/// classified `unsupported_configuration` result on profiles that ignore it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum WidgetSettingsInput {
    /// Ask Azure DevOps to clear settings.
    Null(()),
    /// Replace the opaque settings payload.
    Value(#[schemars(length(max = 65_536))] String),
}

/// Configuration choices when creating a widget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum AddWidgetConfiguration {
    /// Let Azure DevOps apply the widget's own defaults.
    Default,
    /// Pass the settings payload through unchanged.
    Opaque {
        #[schemars(length(max = 65_536))]
        settings: String,
        #[schemars(with = "NonNullableSchema<SettingsVersion>")]
        settings_version: Option<SettingsVersion>,
    },
}

/// Configuration choices when updating an existing widget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum UpdateWidgetConfiguration {
    /// Pass a new settings value or a clear request.
    Opaque {
        /// Explicitly provide a string or `null` to request clearing.
        settings: WidgetSettingsInput,
        #[schemars(with = "NonNullableSchema<SettingsVersion>")]
        settings_version: Option<SettingsVersion>,
    },
}

/// Parameters of `add_dashboard_widget`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddDashboardWidgetParams {
    /// Use the dashboard scope from discovery.
    pub scope: Scope,
    /// Dashboard GUID from list_dashboards or create_dashboard.
    #[schemars(regex(
        pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
    ))]
    pub dashboard_id: String,
    /// Global contribution ID from the widget catalog.
    #[schemars(length(min = 1, max = 256))]
    pub contribution_id: String,
    /// Widget name, 1 to 128 characters.
    #[schemars(length(min = 1, max = 128))]
    pub name: String,
    /// Zero-based position of the widget’s top-left cell.
    pub position: Position,
    /// Widget footprint in cells. Use a size from the catalog.
    pub size: Size,
    /// Configuration mode; `{"mode":"default"}` when omitted.
    #[schemars(with = "NonNullableSchema<AddWidgetConfiguration>")]
    pub configuration: Option<AddWidgetConfiguration>,
}

/// Result of `add_dashboard_widget`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AddDashboardWidgetResult {
    pub widget: WidgetSummary,
}

/// The widget fields an update may change. At least one is required.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
#[schemars(transform = require_nonempty_object)]
pub struct WidgetChanges {
    /// New name, 1 to 128 characters.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 128))]
    pub name: Option<String>,
    /// New grid cell.
    #[schemars(with = "NonNullableSchema<Position>")]
    pub position: Option<Position>,
    /// New footprint.
    #[schemars(with = "NonNullableSchema<Size>")]
    pub size: Option<Size>,
    /// New configuration.
    #[schemars(with = "NonNullableSchema<UpdateWidgetConfiguration>")]
    pub configuration: Option<UpdateWidgetConfiguration>,
}

impl WidgetChanges {
    /// True when nothing would change.
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.position.is_none()
            && self.size.is_none()
            && self.configuration.is_none()
    }
}

/// Parameters of `update_dashboard_widget`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateDashboardWidgetParams {
    /// Use the dashboard scope from discovery.
    pub scope: Scope,
    /// Dashboard GUID from list_dashboards or create_dashboard.
    #[schemars(regex(
        pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
    ))]
    pub dashboard_id: String,
    /// Widget GUID from the dashboard layout.
    #[schemars(regex(
        pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
    ))]
    pub widget_id: String,
    /// The widget revision the caller observed in `get_dashboard`.
    #[schemars(length(min = 1, max = 256))]
    pub expected_revision: String,
    /// Widget fields to change. Omitted fields keep their current values.
    pub changes: WidgetChanges,
}

/// Result of `update_dashboard_widget`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UpdateDashboardWidgetResult {
    pub widget: WidgetSummary,
    /// `false` when no write was dispatched because nothing would change.
    pub changed: bool,
}

/// Parameters of `delete_dashboard_widget`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteDashboardWidgetParams {
    /// Use the dashboard scope from discovery.
    pub scope: Scope,
    /// Dashboard GUID from list_dashboards or create_dashboard.
    #[schemars(regex(
        pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
    ))]
    pub dashboard_id: String,
    /// Widget GUID from the dashboard layout.
    #[schemars(regex(
        pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
    ))]
    pub widget_id: String,
    /// The widget revision the caller observed.
    #[schemars(length(min = 1, max = 256))]
    pub expected_revision: String,
    /// The exact observed widget name.
    #[schemars(length(min = 1, max = 1024))]
    pub confirm_name: String,
}

/// Result of `delete_dashboard_widget`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DeleteDashboardWidgetResult {
    pub widget: WidgetRef,
    pub name: String,
    pub deleted: bool,
}

/// Parameters of `get_dashboard_widget`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetDashboardWidgetParams {
    /// Use the dashboard scope from discovery.
    pub scope: Scope,
    /// Dashboard GUID from list_dashboards or create_dashboard.
    #[schemars(regex(
        pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
    ))]
    pub dashboard_id: String,
    /// Widget GUID from the dashboard layout.
    #[schemars(regex(
        pattern = r"^[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}$"
    ))]
    pub widget_id: String,
    /// Return the opaque settings payload; `false` by default.
    #[schemars(with = "NonNullableSchema<bool>")]
    pub include_settings: Option<bool>,
}

/// Result of `get_dashboard_widget`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GetDashboardWidgetResult {
    pub widget: Widget,
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
    const TEAM: &str = "10000000-0000-4000-8000-000000000004";
    const DASHBOARD: &str = "10000000-0000-4000-8000-000000000002";

    #[test]
    fn scope_canonicalizes_and_rejects_nil_guids() {
        let scope = Scope::Team {
            project_id: PROJECT.to_uppercase(),
            team_id: TEAM.to_string(),
        };
        let canonical = scope.canonical().expect("canonical");
        assert_eq!(canonical.project_id(), PROJECT);
        assert_eq!(canonical.team_id(), Some(TEAM));

        let nil = Scope::Project {
            project_id: "00000000-0000-0000-0000-000000000000".into(),
        };
        assert_eq!(
            nil.canonical().expect_err("nil").reason,
            DashboardReason::InvalidInput
        );
    }

    #[test]
    fn nested_dashboard_inputs_reject_unknown_fields() {
        assert!(
            serde_json::from_value::<Scope>(serde_json::json!({
                "kind": "project",
                "project_id": PROJECT,
                "team_id": TEAM
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<Position>(serde_json::json!({
                "row": 0,
                "column": 0,
                "ignored": true
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<Size>(serde_json::json!({
                "rows": 1,
                "columns": 1,
                "ignored": true
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<SettingsVersion>(serde_json::json!({
                "major": 1,
                "minor": 0,
                "patch": 0,
                "ignored": true
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<AddWidgetConfiguration>(serde_json::json!({
                "mode": "opaque",
                "settings": "{}",
                "ignored": true
            }))
            .is_err()
        );
    }

    #[test]
    fn scope_serializes_with_a_kind_discriminator() {
        let value = serde_json::to_value(Scope::Project {
            project_id: PROJECT.into(),
        })
        .expect("serialize");
        assert_eq!(value["kind"], "project");
        assert_eq!(value["project_id"], PROJECT);

        let parsed: Scope = serde_json::from_value(
            serde_json::json!({"kind": "team", "project_id": PROJECT, "team_id": TEAM}),
        )
        .expect("deserialize team scope");
        assert_eq!(parsed.team_id(), Some(TEAM));
    }

    #[test]
    fn page_input_applies_the_default_size_and_bounds() {
        let page = PageInput::from_options(None, None).expect("defaults");
        assert_eq!(page.offset, 0);
        assert_eq!(page.limit, 25);
        assert!(PageInput::from_options(None, Some(0)).is_err());
        assert!(PageInput::from_options(None, Some(101)).is_err());
        assert!(PageInput::from_options(Some(1_000_001), None).is_err());
    }

    #[test]
    fn page_reports_the_next_offset_only_when_more_remains() {
        let items: Vec<u32> = (0..10).collect();
        let page = PageInput {
            offset: 0,
            limit: 4,
        }
        .page(items, Some(10))
        .expect("page");
        assert_eq!(page.items, vec![0, 1, 2, 3]);
        assert_eq!(page.next_offset, Some(4));
        assert_eq!(page.total, Some(10));

        let last = PageInput {
            offset: 8,
            limit: 4,
        }
        .page((0..10).collect(), Some(10))
        .expect("page");
        assert_eq!(last.items, vec![8, 9]);
        assert_eq!(last.next_offset, None);

        let beyond = PageInput {
            offset: 40,
            limit: 4,
        }
        .page((0..10).collect(), Some(10))
        .expect("an offset past the end is an empty page");
        assert!(beyond.items.is_empty());
        assert_eq!(beyond.next_offset, None);
    }

    #[test]
    fn delete_revision_is_order_independent() {
        let scope = Scope::Project {
            project_id: PROJECT.into(),
        };
        let first = delete_revision_v1(
            "https://dev.azure.com/demo",
            &scope,
            DASHBOARD,
            "7",
            &[
                ("10000000-0000-4000-8000-000000000003".into(), "3".into()),
                ("10000000-0000-4000-8000-000000000008".into(), "2".into()),
            ],
        );
        let reordered = delete_revision_v1(
            "https://dev.azure.com/demo",
            &scope,
            DASHBOARD,
            "7",
            &[
                ("10000000-0000-4000-8000-000000000008".into(), "2".into()),
                ("10000000-0000-4000-8000-000000000003".into(), "3".into()),
            ],
        );
        assert_eq!(first, reordered);
        assert!(first.starts_with("v1:"));
        assert_eq!(first.len(), 3 + 64);

        let other_base = delete_revision_v1(
            "https://tfs.example.com/tfs/DefaultCollection",
            &scope,
            DASHBOARD,
            "7",
            &[],
        );
        let base = delete_revision_v1("https://dev.azure.com/demo", &scope, DASHBOARD, "7", &[]);
        assert_ne!(other_base, base, "the collection base is part of the token");
    }

    #[test]
    fn delete_revision_pins_the_published_format() {
        // Pinned so a change to the serialization cannot silently invalidate a
        // token a caller already holds.
        let scope = Scope::Project {
            project_id: PROJECT.into(),
        };
        let token = delete_revision_v1(
            "https://dev.azure.com/demo",
            &scope,
            DASHBOARD,
            "7",
            &[("10000000-0000-4000-8000-000000000003".into(), "3".into())],
        );
        // The spec publishes this exact token for this exact snapshot, so a
        // serializer drift cannot go unnoticed.
        assert_eq!(
            token,
            "v1:b147e5704befca0350ae9a4c531e0dd4182f98cb02338eba2e41445f3e79be60"
        );
    }

    #[test]
    fn client_errors_map_to_published_reasons() {
        let error: DashboardError =
            DashboardClientError::with_status(DashboardClientErrorKind::Conflict, 409, "conflict")
                .into();
        assert_eq!(error.reason, DashboardReason::RevisionConflict);
        assert_eq!(error.reason.as_str(), "revision_conflict");
        assert_eq!(error.detail, "conflict");
        assert!(!error.hint.is_empty());

        let unexpected: DashboardError = DashboardClientError::new(
            DashboardClientErrorKind::UnexpectedResponse,
            "the upstream collection was incomplete",
        )
        .into();
        assert_eq!(unexpected.reason, DashboardReason::UpstreamRejected);
        assert_eq!(unexpected.reason.as_str(), "upstream_rejected");

        let timeout: DashboardError =
            DashboardClientError::write_unknown("create_dashboard", "timeout").into();
        assert_eq!(timeout.reason, DashboardReason::WriteOutcomeUnknown);
        assert_eq!(timeout.write_outcome, Some(DashboardWriteOutcome::Unknown));
    }

    #[test]
    fn a_catalog_entry_without_a_contribution_id_is_read_only() {
        let entry = WidgetCatalogEntry {
            contribution_id: None,
            name: "Sprint Burndown".into(),
            description: None,
            visible: Some(true),
            enabled: Some(true),
            allowed_sizes: vec![],
        };
        let mapped = widget_type_from_record(&entry);
        assert!(mapped.contribution_id.is_none());
        assert!(mapped.configuration_modes.is_empty());
    }

    #[test]
    fn widget_settings_distinguish_null_from_absent() {
        let record = |settings| WidgetRecord {
            id: DASHBOARD.into(),
            name: "Key requirements".into(),
            revision: Some("3".into()),
            contribution_id: None,
            position: None,
            size: None,
            settings,
            settings_version: None,
        };
        let absent = record(Explicit::Absent);
        let null = record(Explicit::Null);

        let scope = Scope::Project {
            project_id: PROJECT.into(),
        };
        assert_eq!(
            widget_from_record(&scope, DASHBOARD, &absent, true).settings,
            None,
            "an absent settings field is omitted, it is not a payload"
        );
        assert_eq!(
            widget_from_record(&scope, DASHBOARD, &null, true).settings,
            Some(None),
            "an explicit upstream null is reported as null"
        );
        assert_eq!(
            widget_from_record(&scope, DASHBOARD, &absent, false).settings,
            None
        );
        assert_eq!(
            widget_from_record(&scope, DASHBOARD, &null, false).settings,
            None
        );
    }
}
