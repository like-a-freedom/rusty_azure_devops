//! Dashboard client port models and private Azure REST wire models.
//!
//! Port models express the operation's intent and normalized results without
//! REST aliases. The `Wire*` types mirror JSON at the adapter boundary and are
//! visible only to the parent adapter module. Provenance for each wire field
//! family is recorded in the sanitized fixtures and durable dashboard contract.

use serde::{Deserialize, Deserializer, Serialize};

/// Distinguishes "property absent" from "property present and null".
///
/// `Option<T>` cannot express both, and the dashboard API distinguishes them:
/// an absent `settings` means "no information reported", while `settings: null`
/// is an explicit upstream null (spec: `get_dashboard_widget`).
///
/// Serializing `Absent` emits `null`, so every request field that uses this type
/// must carry `#[serde(skip_serializing_if = "Explicit::is_absent")]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Explicit<T> {
    /// The property was not present.
    #[default]
    Absent,
    /// The property was present with a JSON `null`.
    Null,
    /// The property was present with a value.
    Value(T),
}

impl<T> Explicit<T> {
    /// True when the property was absent from the payload.
    pub fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }

    /// The value when one was present.
    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Value(value) => Some(value),
            _ => None,
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Explicit<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Option::<T>::deserialize(deserializer)? {
            None => Self::Null,
            Some(value) => Self::Value(value),
        })
    }
}

impl<T: Serialize> Serialize for Explicit<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Absent | Self::Null => serializer.serialize_none(),
            Self::Value(value) => value.serialize(serializer),
        }
    }
}

/// A grid cell in the client port's zero-based coordinate system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridPosition {
    pub row: i32,
    pub column: i32,
}

/// Widget footprint, expressed as rows and columns in the client port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WidgetSize {
    pub rows: i32,
    pub columns: i32,
}

/// Version of an opaque widget settings payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsFormatVersion {
    pub major: i64,
    pub minor: i64,
    pub patch: i64,
}

/// Dashboard kind as observed by the adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DashboardScopeKind {
    Project,
    Team,
    Unknown(String),
}

impl DashboardScopeKind {
    pub(super) fn rest_value(&self) -> &str {
        match self {
            Self::Project => DASHBOARD_SCOPE_PROJECT,
            Self::Team => DASHBOARD_SCOPE_TEAM,
            Self::Unknown(value) => value,
        }
    }
}

/// The dashboard's refresh setting, preserving values the client does not
/// interpret so metadata replacements can carry them forward unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshInterval {
    Disabled,
    EveryMinutes(i64),
    Unknown(i64),
}

impl RefreshInterval {
    pub(crate) fn from_rest_value(value: i64) -> Self {
        match value {
            0 => Self::Disabled,
            minutes if minutes > 0 => Self::EveryMinutes(minutes),
            other => Self::Unknown(other),
        }
    }

    fn rest_value(self) -> i64 {
        match self {
            Self::Disabled => 0,
            Self::EveryMinutes(minutes) | Self::Unknown(minutes) => minutes,
        }
    }

    /// Interpret whether automatic refresh is enabled when the REST value is known.
    ///
    /// Returns `None` for an unknown upstream interval so callers do not guess.
    pub fn is_enabled(self) -> Option<bool> {
        match self {
            Self::Disabled => Some(false),
            Self::EveryMinutes(_) => Some(true),
            Self::Unknown(_) => None,
        }
    }
}

/// Project metadata returned by the client port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
}

/// Team metadata returned by the client port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamRecord {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

/// Dashboard metadata normalized by the client adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct DashboardRecord {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub revision: Option<String>,
    pub web_url: Option<String>,
    pub scope_kind: Option<DashboardScopeKind>,
    pub refresh: Option<RefreshInterval>,
    pub position: Option<i64>,
    pub owner_id: Option<String>,
    pub team_id: Option<String>,
    /// `None` when the service omitted the collection; `Some(vec![])` when it
    /// explicitly reported an empty layout.
    pub widgets: Option<Vec<WidgetRecord>>,
}

/// Widget metadata normalized by the client adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct WidgetRecord {
    pub id: String,
    pub name: String,
    pub revision: Option<String>,
    pub contribution_id: Option<String>,
    pub position: Option<GridPosition>,
    pub size: Option<WidgetSize>,
    pub settings: Explicit<serde_json::Value>,
    pub settings_version: Option<SettingsFormatVersion>,
}

/// A catalog entry normalized to the contribution key and supported sizes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WidgetCatalogEntry {
    pub contribution_id: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub visible: Option<bool>,
    pub enabled: Option<bool>,
    pub allowed_sizes: Vec<WidgetSize>,
}

/// Grid cell of a widget. Upstream names both fields `row` and `column`.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct WirePosition {
    pub row: i32,
    pub column: i32,
}

/// Widget footprint in grid cells. Upstream calls the fields `rowSpan` and
/// `columnSpan`; our public vocabulary calls them `rows` and `columns`.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct WireSize {
    #[serde(rename = "rowSpan")]
    pub row_span: i32,
    #[serde(rename = "columnSpan")]
    pub column_span: i32,
}

/// Semantic version of a widget's opaque settings payload.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct WireSettingsVersion {
    pub major: i64,
    pub minor: i64,
    pub patch: i64,
}

/// The nested dashboard reference a widget carries its parent `eTag` in.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct WireDashboardRef {
    #[serde(rename = "eTag", default)]
    pub etag: Option<String>,
}

/// A project as Core `projects/get` reports it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct WireProject {
    pub id: String,
    pub name: String,
}

/// A team as Core `teams/get` reports it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct WireTeam {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// The `{count, value}` envelope every dashboard-service collection returns.
///
/// `value` is required: a payload without it is not an empty list, it is an
/// unreadable answer, and the caller must not be told "nothing found".
#[derive(Clone, Debug, Deserialize)]
pub(super) struct WireList<T> {
    #[serde(default)]
    pub count: Option<u64>,
    pub value: Vec<T>,
}

/// A dashboard as the dashboard service reports it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(super) struct WireDashboard {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "eTag", default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(rename = "dashboardScope", default)]
    pub dashboard_scope: Option<String>,
    #[serde(rename = "refreshInterval", default)]
    pub refresh_interval: Option<i64>,
    #[serde(default)]
    pub position: Option<i64>,
    #[serde(rename = "ownerId", default)]
    pub owner_id: Option<String>,
    #[serde(rename = "groupId", default)]
    pub group_id: Option<String>,
    /// `None` when the response does not embed the collection at all;
    /// `Some(vec![])` when it embeds an empty one. The distinction matters and
    /// is the reason this is not flattened into a plain `Vec`.
    #[serde(default)]
    pub widgets: Option<Vec<WireWidget>>,
}

/// A dashboard widget as the widget endpoints report it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(super) struct WireWidget {
    pub id: String,
    pub name: String,
    #[serde(rename = "eTag", default)]
    pub etag: Option<String>,
    #[serde(rename = "contributionId", default)]
    pub contribution_id: Option<String>,
    #[serde(rename = "typeId", default)]
    pub type_id: Option<String>,
    #[serde(default)]
    pub position: Option<WirePosition>,
    #[serde(default)]
    pub size: Option<WireSize>,
    /// Opaque settings payload. `Explicit::Null` and `Explicit::Absent` are
    /// different facts and both are reported as-is.
    #[serde(default)]
    pub settings: Explicit<serde_json::Value>,
    #[serde(rename = "settingsVersion", default)]
    pub settings_version: Option<WireSettingsVersion>,
    #[serde(default)]
    pub dashboard: Option<WireDashboardRef>,
    #[serde(rename = "areSettingsBlocked", default)]
    pub are_settings_blocked: Option<bool>,
    #[serde(rename = "isNameConfigurable", default)]
    pub is_name_configurable: Option<bool>,
}

/// One entry of the widget catalog.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct WireWidgetType {
    /// Global write key. Absent on catalogs that only expose the deprecated
    /// `typeId`; such an entry is read-only for us.
    #[serde(rename = "contributionId", default)]
    pub contribution_id: Option<String>,
    #[serde(rename = "typeId", default)]
    pub type_id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Upstream field name is `isVisibleFromCatalog`.
    #[serde(rename = "isVisibleFromCatalog", default)]
    pub is_visible_from_catalog: Option<bool>,
    #[serde(rename = "isEnabled", default)]
    pub is_enabled: Option<bool>,
    #[serde(rename = "allowedSizes", default)]
    pub allowed_sizes: Vec<WireSize>,
}

/// The widget catalog response. It has no `count` and no `value`.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct WireWidgetTypes {
    #[serde(rename = "widgetTypes")]
    pub widget_types: Vec<WireWidgetType>,
}

/// The dashboard value `DashboardScope` accepts on create, per profile.
pub(super) const DASHBOARD_SCOPE_PROJECT: &str = "project";
/// Team dashboards report and accept this value.
pub(super) const DASHBOARD_SCOPE_TEAM: &str = "project_Team";

/// Port request to create an empty dashboard. Scope is supplied separately to
/// the client method so path selection cannot drift from the requested scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateDashboardRequest {
    pub name: String,
    pub description: Option<String>,
    pub refresh_interval_minutes: i64,
}

impl CreateDashboardRequest {
    /// Create a request with an automatic refresh interval in minutes.
    pub fn new(name: impl Into<String>, refresh_interval_minutes: i64) -> Self {
        Self {
            name: name.into(),
            description: None,
            refresh_interval_minutes,
        }
    }

    /// Include a description; an empty string remains distinct from omission.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// Port request to replace dashboard metadata while preserving observed fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateDashboardMetadataRequest {
    pub name: String,
    pub description: Option<String>,
    pub refresh_interval_minutes: i64,
    pub scope_kind: Option<DashboardScopeKind>,
    pub position: Option<i64>,
    pub owner_id: Option<String>,
    pub team_id: Option<String>,
    pub expected_revision: Option<String>,
}

impl UpdateDashboardMetadataRequest {
    /// Preserve every writable metadata field reported by the adapter.
    pub fn from_observed(observed: &DashboardRecord) -> Self {
        Self {
            name: observed.name.clone(),
            description: observed.description.clone(),
            refresh_interval_minutes: observed
                .refresh
                .map(RefreshInterval::rest_value)
                .unwrap_or(0),
            scope_kind: observed.scope_kind.clone(),
            position: observed.position,
            owner_id: observed.owner_id.clone(),
            team_id: observed.team_id.clone(),
            expected_revision: observed.revision.clone(),
        }
    }

    /// Replace the name.
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Replace the description; an empty string clears it.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Replace the automatic-refresh interval in minutes (`0` = off).
    pub fn with_refresh_interval_minutes(mut self, minutes: i64) -> Self {
        self.refresh_interval_minutes = minutes;
        self
    }
}

/// Port request to add a catalog widget to a dashboard.
#[derive(Clone, Debug, PartialEq)]
pub struct AddWidgetRequest {
    pub name: String,
    pub contribution_id: String,
    pub position: GridPosition,
    pub size: WidgetSize,
    pub settings: Option<String>,
    pub settings_version: Option<SettingsFormatVersion>,
}

/// Port request to update a widget using revisions from the observed objects.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateWidgetRequest {
    pub expected_revision: Option<String>,
    pub dashboard_revision: Option<String>,
    pub name: String,
    pub contribution_id: String,
    pub position: GridPosition,
    pub size: WidgetSize,
    pub settings: Option<String>,
    pub settings_version: Option<SettingsFormatVersion>,
}

impl UpdateWidgetRequest {
    /// Carry the observed identity and change no settings.
    pub fn from_observed(
        expected_revision: Option<String>,
        name: impl Into<String>,
        contribution_id: impl Into<String>,
        position: GridPosition,
        size: WidgetSize,
    ) -> Self {
        Self {
            expected_revision,
            dashboard_revision: None,
            name: name.into(),
            contribution_id: contribution_id.into(),
            position,
            size,
            settings: None,
            settings_version: None,
        }
    }

    /// Include the parent dashboard revision used to validate the layout.
    pub fn with_dashboard_revision(mut self, revision: Option<String>) -> Self {
        self.dashboard_revision = revision;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_and_null_settings_stay_distinguishable() {
        let absent: WireWidget =
            serde_json::from_str(r#"{"id":"a","name":"n"}"#).expect("widget without settings");
        let null: WireWidget = serde_json::from_str(r#"{"id":"a","name":"n","settings":null}"#)
            .expect("null settings");
        let value: WireWidget = serde_json::from_str(r#"{"id":"a","name":"n","settings":"{}"}"#)
            .expect("settings value");

        assert!(absent.settings.is_absent());
        assert_eq!(null.settings, Explicit::Null);
        assert_eq!(
            value.settings,
            Explicit::Value(serde_json::Value::String("{}".into()))
        );
    }

    #[test]
    fn dashboard_without_widgets_differs_from_empty_collection() {
        let absent: WireDashboard =
            serde_json::from_str(r#"{"id":"a","name":"n"}"#).expect("dashboard");
        let empty: WireDashboard =
            serde_json::from_str(r#"{"id":"a","name":"n","widgets":[]}"#).expect("dashboard");

        assert_eq!(absent.widgets, None);
        assert_eq!(empty.widgets, Some(vec![]));
    }

    #[test]
    fn metadata_update_preserves_observed_values() {
        let dashboard = DashboardRecord {
            id: "a".into(),
            name: "n".into(),
            description: Some("d".into()),
            revision: Some("7".into()),
            web_url: None,
            scope_kind: Some(DashboardScopeKind::Project),
            refresh: Some(RefreshInterval::EveryMinutes(5)),
            position: Some(1),
            owner_id: Some("o".into()),
            team_id: None,
            widgets: Some(vec![]),
        };
        let request = UpdateDashboardMetadataRequest::from_observed(&dashboard);

        assert_eq!(request.expected_revision.as_deref(), Some("7"));
        assert_eq!(request.scope_kind, Some(DashboardScopeKind::Project));
        assert_eq!(request.refresh_interval_minutes, 5);
        assert_eq!(request.position, Some(1));
    }

    #[test]
    fn patch_carries_the_observed_identity() {
        let patch = UpdateWidgetRequest::from_observed(
            Some("3".to_string()),
            "Key requirements",
            "ms.example.Tile",
            GridPosition { row: 0, column: 1 },
            WidgetSize {
                rows: 1,
                columns: 2,
            },
        );
        assert_eq!(patch.name, "Key requirements");
        assert_eq!(patch.contribution_id, "ms.example.Tile");
        assert_eq!(patch.expected_revision.as_deref(), Some("3"));
        assert_eq!(patch.position.column, 1);
        assert_eq!(patch.size.columns, 2);
        assert!(patch.settings.is_none());
        assert!(patch.settings_version.is_none());
    }

    #[test]
    fn create_request_keeps_user_intent_without_scope_or_wire_names() {
        let request = CreateDashboardRequest::new("Named", 0).with_description("Details");

        assert_eq!(request.name, "Named");
        assert_eq!(request.refresh_interval_minutes, 0);
        assert_eq!(request.description.as_deref(), Some("Details"));
    }

    #[test]
    fn widget_sizes_use_the_upstream_property_names() {
        let size: WireSize = serde_json::from_str(r#"{"rowSpan":2,"columnSpan":3}"#).expect("size");
        assert_eq!(size.row_span, 2);
        assert_eq!(size.column_span, 3);
        let back = serde_json::to_value(size).expect("serialize");
        assert_eq!(back["rowSpan"], 2);
        assert_eq!(back["columnSpan"], 3);
    }
}
