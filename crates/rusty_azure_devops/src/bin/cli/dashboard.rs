//! Dashboard command glue for `ado-cli`: shared argument groups, settings
//! input, delete confirmation and human-readable rendering.
//!
//! The commands themselves are declared in `cli.rs` so the whole surface stays
//! in one clap enum. This module owns everything that is dashboard-specific and
//! has no dependency on the server beyond `DashboardOperations`.

use std::io::IsTerminal;

use clap::Args;
use rusty_azure_devops::{
    AddDashboardWidgetResult, AddWidgetConfiguration, CommandError, CreateDashboardResult,
    DashboardError, DashboardReason, DashboardToolResult, DeleteDashboardResult,
    DeleteDashboardWidgetResult, GetDashboardResult, GetDashboardWidgetResult,
    ListDashboardWidgetTypesResult, ListDashboardsResult, ListTeamsResult, MAX_SETTINGS_BYTES,
    Position, Scope, Size, UpdateDashboardResult, UpdateDashboardWidgetResult,
    UpdateWidgetConfiguration, WidgetSettingsInput, escape_terminal, escape_terminal_inline,
};
use tokio::io::{AsyncRead, AsyncReadExt};

/// `--project-id`, `--scope`, `--team-id`, shared by every object command.
#[derive(Args, Debug, Clone)]
pub(crate) struct ScopeArgs {
    /// Project GUID that owns the dashboard.
    #[arg(long, value_name = "UUID")]
    pub(crate) project_id: String,

    /// Scope of the dashboard: project or team.
    #[arg(long, value_parser = ["project", "team"])]
    pub(crate) scope: String,

    /// Team GUID. Required with --scope team.
    #[arg(long, value_name = "UUID", required_if_eq("scope", "team"))]
    pub(crate) team_id: Option<String>,
}

impl ScopeArgs {
    /// Reject scope flags that would otherwise be silently discarded.
    pub(crate) fn validate(&self) -> Result<(), String> {
        match (self.scope.as_str(), self.team_id.is_some()) {
            ("project", true) => Err("--team-id is only valid with --scope team".into()),
            ("team", false) => Err("--team-id is required with --scope team".into()),
            ("project" | "team", _) => Ok(()),
            _ => Err("--scope must be project or team".into()),
        }
    }

    /// The typed scope. GUID validation happens in the domain layer.
    pub(crate) fn to_scope(&self) -> Scope {
        match self.scope.as_str() {
            "team" => Scope::team(
                self.project_id.clone(),
                self.team_id.clone().unwrap_or_default(),
            ),
            _ => Scope::project(self.project_id.clone()),
        }
    }
}

/// `--settings-file` and `--settings-version`, shared by add and update.
#[derive(Args, Debug, Clone)]
pub(crate) struct SettingsArgs {
    /// UTF-8 file holding the opaque settings payload; '-' reads stdin.
    #[arg(long, value_name = "FILE")]
    pub(crate) settings_file: Option<String>,

    /// Settings format version, MAJOR.MINOR.PATCH.
    #[arg(long, value_name = "MAJOR.MINOR.PATCH")]
    pub(crate) settings_version: Option<String>,
}

impl SettingsArgs {
    fn version(&self) -> Result<Option<rusty_azure_devops::SettingsVersion>, String> {
        let Some(raw) = self.settings_version.as_deref() else {
            return Ok(None);
        };
        let mut parts = raw.split('.');
        let (Some(major), Some(minor), Some(patch), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(format!(
                "--settings-version must be MAJOR.MINOR.PATCH, got '{raw}'"
            ));
        };
        let parse = |value: &str, name: &str| {
            value
                .parse::<i64>()
                .ok()
                .ok_or_else(|| format!("--settings-version {name} must be an integer"))
        };
        let version = rusty_azure_devops::SettingsVersion {
            major: parse(major, "major")?,
            minor: parse(minor, "minor")?,
            patch: parse(patch, "patch")?,
        };
        version.validate().map_err(|error| error.detail)?;
        Ok(Some(version))
    }

    /// Build the configuration for a new widget, if one was requested.
    pub(crate) async fn for_add(&self) -> Result<Option<AddWidgetConfiguration>, String> {
        Ok(self.payload().await?.map(|(settings, settings_version)| {
            AddWidgetConfiguration::Opaque {
                settings,
                settings_version,
            }
        }))
    }

    async fn payload(
        &self,
    ) -> Result<Option<(String, Option<rusty_azure_devops::SettingsVersion>)>, String> {
        if let Some(path) = &self.settings_file {
            let version = self.version()?;
            return Ok(Some((read_settings(path).await?, version)));
        }
        if self.settings_version.is_some() {
            return Err("--settings-version requires --settings-file".into());
        }
        Ok(None)
    }
}

#[derive(Args, Debug, Clone)]
pub(crate) struct UpdateConfigurationArgs {
    #[command(flatten)]
    pub(crate) settings: SettingsArgs,

    /// Request a settings clear. Azure DevOps ignores this payload, so the
    /// command returns unsupported_configuration without sending a write.
    #[arg(long, conflicts_with = "settings_file")]
    pub(crate) clear_settings: bool,
}

impl UpdateConfigurationArgs {
    /// Build a configuration change for an existing widget, if one was asked for.
    pub(crate) async fn for_update(&self) -> Result<Option<UpdateWidgetConfiguration>, String> {
        if self.clear_settings {
            return Ok(Some(UpdateWidgetConfiguration::Opaque {
                settings: WidgetSettingsInput::Null(()),
                settings_version: self.settings.version()?,
            }));
        }
        Ok(self
            .settings
            .payload()
            .await?
            .map(
                |(settings, settings_version)| UpdateWidgetConfiguration::Opaque {
                    settings: WidgetSettingsInput::Value(settings),
                    settings_version,
                },
            ))
    }
}

/// Read a UTF-8 settings payload, bounded, from a file or stdin.
async fn read_settings(path: &str) -> Result<String, String> {
    let bytes = if path == "-" {
        if std::io::stdin().is_terminal() {
            return Err("--settings-file - needs a piped input, not a terminal".into());
        }
        let stdin = tokio::io::stdin();
        read_bounded_settings(stdin)
            .await
            .map_err(|error| format!("cannot read stdin: {error}"))?
    } else {
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|error| format!("cannot read settings file {path}: {error}"))?;
        read_bounded_settings(file)
            .await
            .map_err(|error| format!("cannot read settings file {path}: {error}"))?
    };
    String::from_utf8(bytes).map_err(|_| "settings payload is not valid UTF-8".to_string())
}

async fn read_bounded_settings(reader: impl AsyncRead + Unpin) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(MAX_SETTINGS_BYTES + 1);
    reader
        .take((MAX_SETTINGS_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| error.to_string())?;
    if bytes.len() > MAX_SETTINGS_BYTES {
        return Err(format!(
            "settings payload is larger than {MAX_SETTINGS_BYTES} bytes"
        ));
    }
    Ok(bytes)
}

/// A CLI-side argument problem, reported through the same envelope as a
/// server refusal.
pub(crate) fn invalid_input(detail: String) -> CommandError {
    CommandError::new(
        "invalid_input",
        detail,
        "See --help for the accepted flags.".to_string(),
    )
}

/// Resolve the name a delete must be confirmed with.
///
/// `--confirm-name` is used as given. Without it, an interactive terminal is
/// asked to retype the observed name; anywhere else the operation fails with
/// `confirmation_required`, so an agent never deletes by guessing.
pub(crate) async fn confirm_name(
    provided: Option<String>,
    preview: Option<String>,
) -> Result<String, CommandError> {
    if let Some(name) = provided {
        return Ok(name);
    }
    let Some(preview) = preview.filter(|_| std::io::stdin().is_terminal()) else {
        return Err(CommandError::from(DashboardError::new(
            DashboardReason::ConfirmationRequired,
            "delete needs --confirm-name outside an interactive terminal",
        )
        .with_hint(
            "Read the object, then pass its exact name with --confirm-name and the observed revision.",
        )));
    };
    tokio::task::spawn_blocking(move || prompt_confirm_name(&preview))
        .await
        .map_err(|_| confirmation_error("the confirmation input task failed"))?
}

/// Refuse an interactive delete prompt when the supplied revision is already
/// stale. The operation still rechecks the snapshot after the prompt.
pub(crate) fn require_matching_revision(
    expected: &str,
    observed: Option<&str>,
    resource: &str,
) -> Result<(), CommandError> {
    let Some(observed) = observed else {
        return Err(DashboardError::new(
            DashboardReason::RevisionUnavailable,
            format!("{resource} does not report a revision"),
        )
        .into());
    };
    if expected != observed {
        return Err(DashboardError::new(
            DashboardReason::RevisionConflict,
            format!("{resource} changed after the supplied revision was read"),
        )
        .into());
    }
    Ok(())
}

fn prompt_confirm_name(preview: &str) -> Result<String, CommandError> {
    eprintln!("{preview}");
    eprintln!("A concurrent edit is possible. The delete re-reads the target.");
    eprintln!("Type the exact name to confirm:");
    let mut line = String::new();
    if std::io::BufRead::read_line(&mut std::io::stdin().lock(), &mut line).is_err() {
        return Err(confirmation_error("no name was entered"));
    }
    let typed = line.trim_end_matches(['\n', '\r']).to_string();
    if typed.trim().is_empty() {
        return Err(confirmation_error("the delete was not confirmed"));
    }
    Ok(typed)
}

fn confirmation_error(detail: &str) -> CommandError {
    CommandError::from(DashboardError::new(
        DashboardReason::ConfirmationRequired,
        detail,
    ))
}

/// Print one dashboard result as the shared envelope.
fn print_envelope<T: serde::Serialize>(data: &T) {
    let envelope = DashboardToolResult::success(data);
    println!(
        "{}",
        serde_json::to_string_pretty(&envelope).unwrap_or_else(|_| "{}".to_string())
    );
}

/// Report a result: JSON goes out as the envelope, text as a short digest.
pub(crate) fn report<T: serde::Serialize>(
    result: Result<T, DashboardError>,
    json: bool,
    human: impl FnOnce(&T),
) {
    match result {
        Ok(data) => {
            if json {
                print_envelope(&data);
            } else {
                human(&data);
            }
        }
        Err(error) => CommandError::from(error).report(json),
    }
}

fn print_page(
    offset: usize,
    limit: usize,
    shown: usize,
    next: Option<usize>,
    total: Option<usize>,
) {
    print!("Showing {shown} from offset {offset} (limit {limit})");
    if let Some(total) = total {
        print!(" of {total}");
    }
    match next {
        Some(next) => println!("; next offset {next}."),
        None => println!("; last page."),
    }
}

pub(crate) fn scope_label(scope: &Scope) -> String {
    match scope {
        Scope::Project { project_id } => {
            format!("project {}", escape_terminal_inline(project_id))
        }
        Scope::Team {
            project_id,
            team_id,
        } => format!(
            "team {} of project {}",
            escape_terminal_inline(team_id),
            escape_terminal_inline(project_id)
        ),
    }
}

pub(crate) fn teams(result: &ListTeamsResult) {
    println!(
        "Project: {} ({})",
        escape_terminal_inline(&result.project.name),
        escape_terminal_inline(&result.project.id)
    );
    if result.teams.items.is_empty() {
        println!("No visible teams on this page.");
    }
    for team in &result.teams.items {
        println!(
            "  {}  {}",
            escape_terminal_inline(&team.id),
            escape_terminal_inline(&team.name)
        );
    }
    print_page(
        result.teams.offset,
        result.teams.limit,
        result.teams.items.len(),
        result.teams.next_offset,
        result.teams.total,
    );
}

pub(crate) fn dashboards(result: &ListDashboardsResult) {
    println!(
        "Project: {} ({})",
        escape_terminal_inline(&result.project.name),
        escape_terminal_inline(&result.project.id)
    );
    if result.dashboards.items.is_empty() {
        println!("No dashboards match.");
    }
    for dashboard in &result.dashboards.items {
        println!(
            "  {}  {}  [{}]",
            escape_terminal_inline(&dashboard.dashboard_id),
            escape_terminal_inline(&dashboard.name),
            scope_label(&dashboard.scope)
        );
    }
    print_page(
        result.dashboards.offset,
        result.dashboards.limit,
        result.dashboards.items.len(),
        result.dashboards.next_offset,
        result.dashboards.total,
    );
}

fn print_widget_rows(widgets: &[rusty_azure_devops::WidgetSummary]) {
    if widgets.is_empty() {
        println!("No widgets on this page.");
        return;
    }
    println!(
        "{:<38} {:<32} {:>4} {:>7} {:>5} {:>8} {:>5}",
        "id", "name", "row", "column", "rows", "columns", "rev"
    );
    for widget in widgets {
        let (row, column) = widget
            .position
            .map(|p| (p.row.to_string(), p.column.to_string()))
            .unwrap_or_else(|| ("-".into(), "-".into()));
        let (rows, columns) = widget
            .size
            .map(|s| (s.rows.to_string(), s.columns.to_string()))
            .unwrap_or_else(|| ("-".into(), "-".into()));
        println!(
            "{:<38} {:<32} {:>4} {:>7} {:>5} {:>8} {:>5}",
            escape_terminal_inline(&widget.widget_id),
            escape_terminal_inline(&widget.name),
            row,
            column,
            rows,
            columns,
            escape_terminal_inline(widget.revision.as_deref().unwrap_or("-"))
        );
    }
}

fn print_dashboard_header(dashboard: &rusty_azure_devops::Dashboard) {
    println!("Name: {}", escape_terminal_inline(&dashboard.name));
    println!("ID: {}", escape_terminal_inline(&dashboard.dashboard_id));
    println!("Scope: {}", scope_label(&dashboard.scope));
    if let Some(description) = &dashboard.description {
        println!("Description: {}", escape_terminal(description));
    }
    if let Some(enabled) = dashboard.refresh_enabled {
        println!("Automatic refresh: {}", if enabled { "on" } else { "off" });
    }
    if let Some(revision) = &dashboard.revision {
        println!("Revision: {}", escape_terminal_inline(revision));
    }
    if let Some(count) = dashboard.widget_count {
        println!("Widgets: {count}");
    }
    if let Some(token) = &dashboard.delete_revision {
        println!("Delete revision: {}", escape_terminal_inline(token));
    } else if dashboard.revision.is_some() {
        println!("Delete revision: unavailable (a widget reports no revision)");
    }
    if let Some(url) = &dashboard.web_url {
        println!("Web: {}", escape_terminal_inline(url));
    }
}

pub(crate) fn dashboard(result: &GetDashboardResult) {
    print_dashboard_header(&result.dashboard);
    println!("Layout:");
    print_widget_rows(&result.widgets.items);
    print_page(
        result.widgets.offset,
        result.widgets.limit,
        result.widgets.items.len(),
        result.widgets.next_offset,
        result.widgets.total,
    );
}

pub(crate) fn dashboard_created(result: &CreateDashboardResult) {
    println!("Created dashboard.");
    print_dashboard_header(&result.dashboard);
    println!(
        "Next: ado-cli list-dashboard-widget-types --project-id {}",
        escape_terminal_inline(result.dashboard.scope.project_id())
    );
}

pub(crate) fn dashboard_updated(result: &UpdateDashboardResult) {
    if !result.changed {
        println!("No change: the request matched the stored dashboard. Nothing was written.");
    } else {
        println!("Updated dashboard.");
    }
    print_dashboard_header(&result.dashboard);
}

pub(crate) fn dashboard_deleted(result: &DeleteDashboardResult) {
    println!(
        "Deleted dashboard with {} widget(s).",
        result.observed_widget_count
    );
    println!("Name: {}", escape_terminal_inline(&result.name));
    println!(
        "ID: {}",
        escape_terminal_inline(&result.dashboard.dashboard_id)
    );
    println!("Scope: {}", scope_label(&result.dashboard.scope));
}

pub(crate) fn dashboard_deleted_with_revision(
    result: &DeleteDashboardResult,
    expected_delete_revision: &str,
) {
    dashboard_deleted(result);
    println!(
        "Delete revision: {}",
        escape_terminal_inline(expected_delete_revision)
    );
}

fn print_widget_identity(
    name: &str,
    widget_id: &str,
    dashboard_id: &str,
    scope: &Scope,
    revision: Option<&str>,
) {
    println!("Name: {}", escape_terminal_inline(name));
    println!("ID: {}", escape_terminal_inline(widget_id));
    println!("Dashboard: {}", escape_terminal_inline(dashboard_id));
    println!("Scope: {}", scope_label(scope));
    println!(
        "Revision: {}",
        escape_terminal_inline(revision.unwrap_or("unavailable"))
    );
}

pub(crate) fn widget_types(result: &ListDashboardWidgetTypesResult) {
    if result.widget_types.items.is_empty() {
        println!("No widget types match.");
    }
    for widget_type in &result.widget_types.items {
        let modes: Vec<&str> = widget_type
            .configuration_modes
            .iter()
            .map(|mode| match mode {
                rusty_azure_devops::ConfigurationMode::Default => "default",
                rusty_azure_devops::ConfigurationMode::Opaque => "opaque",
            })
            .collect();
        let sizes: Vec<String> = widget_type
            .allowed_sizes
            .iter()
            .map(|size| format!("{}x{}", size.rows, size.columns))
            .collect();
        println!(
            "  {}  {}  sizes: {}  modes: {}",
            escape_terminal_inline(widget_type.contribution_id.as_deref().unwrap_or("-")),
            escape_terminal_inline(&widget_type.name),
            if sizes.is_empty() {
                "-".to_string()
            } else {
                sizes.join(", ")
            },
            if modes.is_empty() {
                "read-only".to_string()
            } else {
                modes.join(", ")
            }
        );
    }
    print_page(
        result.widget_types.offset,
        result.widget_types.limit,
        result.widget_types.items.len(),
        result.widget_types.next_offset,
        result.widget_types.total,
    );
}

pub(crate) fn widget(result: &GetDashboardWidgetResult) {
    let widget = &result.widget;
    println!("Name: {}", escape_terminal_inline(&widget.name));
    println!("ID: {}", escape_terminal_inline(&widget.widget_id));
    println!(
        "Dashboard: {}",
        escape_terminal_inline(&widget.dashboard_id)
    );
    println!("Scope: {}", scope_label(&widget.scope));
    if let Some(contribution) = &widget.contribution_id {
        println!("Contribution: {}", escape_terminal_inline(contribution));
    }
    if let Some(position) = widget.position {
        println!("Position: row {} column {}", position.row, position.column);
    }
    if let Some(size) = widget.size {
        println!("Size: {}x{} cells", size.rows, size.columns);
    }
    if let Some(revision) = &widget.revision {
        println!("Revision: {}", escape_terminal_inline(revision));
    }
    match &widget.settings {
        Some(Some(settings)) => println!("Settings: {}", escape_terminal(settings)),
        Some(None) => println!("Settings: null (explicit)"),
        None => println!("Settings: not requested (--include-settings)"),
    }
    if let Some(version) = widget.settings_version {
        println!(
            "Settings version: {}.{}.{}",
            version.major, version.minor, version.patch
        );
    }
}

pub(crate) fn widget_added(result: &AddDashboardWidgetResult, uses_default_settings: bool) {
    let widget = &result.widget;
    if let Some(position) = widget.position {
        println!(
            "Added widget at row {} column {}.",
            position.row, position.column
        );
    } else {
        println!("Added widget.");
    }
    print_widget_identity(
        &widget.name,
        &widget.widget_id,
        &widget.dashboard_id,
        &widget.scope,
        widget.revision.as_deref(),
    );
    if uses_default_settings {
        println!("This widget may require configuration in Azure DevOps.");
    }
    let team_arg = widget.scope.team_id().map_or_else(String::new, |team_id| {
        format!(" --team-id {}", escape_terminal_inline(team_id))
    });
    println!(
        "Next: ado-cli get-dashboard {} --project-id {} --scope {}{team_arg} --json",
        escape_terminal_inline(&widget.dashboard_id),
        escape_terminal_inline(widget.scope.project_id()),
        widget.scope.kind_str()
    );
}

pub(crate) fn widget_updated(result: &UpdateDashboardWidgetResult) {
    if result.changed {
        println!("Updated widget.");
    } else {
        println!("No change: the request matched the stored widget. Nothing was written.");
    }
    print_widget_identity(
        &result.widget.name,
        &result.widget.widget_id,
        &result.widget.dashboard_id,
        &result.widget.scope,
        result.widget.revision.as_deref(),
    );
}

pub(crate) fn widget_deleted_with_revision(
    result: &DeleteDashboardWidgetResult,
    expected_revision: &str,
) {
    println!("Deleted widget.");
    print_widget_identity(
        &result.name,
        &result.widget.widget_id,
        &result.widget.dashboard_id,
        &result.widget.scope,
        Some(expected_revision),
    );
    println!("The dashboard and the widget's source data are still there.");
}

/// Reserved for the position/size flags; kept here so the conversion is in one
/// place.
pub(crate) fn position(row: i32, column: i32) -> Position {
    Position { row, column }
}

/// Same for the footprint flags.
pub(crate) fn size(rows: i32, columns: i32) -> Size {
    Size { rows, columns }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_version_parses_three_components() {
        let args = SettingsArgs {
            settings_file: Some("payload.json".into()),
            settings_version: Some("1.2.3".into()),
        };
        let version = args.version().expect("version").expect("some");
        assert_eq!(version.major, 1);
        assert_eq!(version.minor, 2);
        assert_eq!(version.patch, 3);

        let bad = SettingsArgs {
            settings_version: Some("1.2".into()),
            ..args
        };
        assert!(bad.version().is_err());
    }

    #[tokio::test]
    async fn clear_settings_requests_an_explicit_null() {
        let args = UpdateConfigurationArgs {
            settings: SettingsArgs {
                settings_file: None,
                settings_version: None,
            },
            clear_settings: true,
        };
        assert!(matches!(
            args.for_update().await,
            Ok(Some(UpdateWidgetConfiguration::Opaque {
                settings: WidgetSettingsInput::Null(()),
                ..
            }))
        ));
    }

    #[tokio::test]
    async fn settings_reader_stops_at_the_limit_without_waiting_for_eof() {
        use tokio::io::{AsyncWriteExt, duplex};

        let (mut writer, reader) = duplex(MAX_SETTINGS_BYTES + 1);
        writer
            .write_all(&vec![b'x'; MAX_SETTINGS_BYTES + 1])
            .await
            .expect("fill the bounded pipe");

        let error = read_bounded_settings(reader)
            .await
            .expect_err("oversized data is refused before EOF");
        assert!(error.contains("65536"));
    }

    #[tokio::test]
    async fn delete_without_a_name_outside_a_terminal_asks_for_confirmation() {
        let error = confirm_name(None, Some("Release sync".into()))
            .await
            .expect_err("no TTY in tests");
        assert_eq!(error.reason, "confirmation_required");
        assert_eq!(error.exit_code, 3);
    }

    #[tokio::test]
    async fn an_explicit_name_is_used_verbatim() {
        assert_eq!(
            confirm_name(Some("  Release sync ".into()), None)
                .await
                .expect("explicit"),
            "  Release sync ",
            "the confirmation name is compared literally, so it is not trimmed here"
        );
    }

    #[tokio::test]
    async fn json_delete_never_prompts_for_a_confirmation_name() {
        let error = confirm_name(None, None)
            .await
            .expect_err("JSON mode cannot prompt");
        assert_eq!(error.reason, "confirmation_required");
        assert_eq!(error.exit_code, 3);
    }
}
