//! Dashboard operations shared by the CLI and the MCP tools.
//!
//! This layer owns everything the two frontends must agree on: scope
//! verification, pagination and ordering over the currently visible list,
//! which upstream reads are required, and what a result may claim. It never
//! talks to `rmcp` or `clap`, and it never sees a token.

use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use azure_devops_client::dashboard::{
    AddWidgetRequest, ApiVersion, CreateDashboardRequest, DEFAULT_OPERATION_BUDGET,
    DashboardClient, DashboardRecord, Explicit, Mutation, RequestDeadline, SettingsFormatVersion,
    UpdateDashboardMetadataRequest, UpdateWidgetRequest, WidgetCatalogEntry, WidgetRecord,
    WidgetSize,
};

use crate::domain::*;
use azure_devops_client::dashboard::{DashboardScopeKind, GridPosition, RefreshInterval};

#[cfg(test)]
mod fake;

/// Read and write operations over dashboards and their widgets.
///
/// The dashboard surface can be unavailable while the rest of the server works
/// — an unsupported `ADO_API_VERSION`, a broken CA file — so the adapter is
/// stored as a result and every call reports that failure instead of preventing
/// startup.
#[derive(Clone)]
pub struct DashboardOperations {
    client: Result<Arc<dyn DashboardClient>, DashboardError>,
}

struct OperationTrace {
    operation: &'static str,
    api_profile: Option<ApiVersion>,
    deadline: RequestDeadline,
    started: Instant,
    completed: bool,
}

impl OperationTrace {
    fn new(operations: &DashboardOperations, operation: &'static str) -> Self {
        let client = operations.client.as_ref().ok();
        Self {
            operation,
            api_profile: client.map(|client| client.api_version()),
            deadline: client.map_or_else(
                || RequestDeadline::new(DEFAULT_OPERATION_BUDGET),
                |client| client.deadline(),
            ),
            started: Instant::now(),
            completed: false,
        }
    }

    fn record<T>(&mut self, result: &Result<T, DashboardError>) {
        let classification = result
            .as_ref()
            .map(|_| "success")
            .unwrap_or_else(|error| error.reason.as_str());
        self.completed = true;
        self.log(classification);
    }

    fn log(&self, classification: &str) {
        tracing::info!(
            operation = self.operation,
            api_profile = self
                .api_profile
                .map(ApiVersion::dashboards)
                .unwrap_or("unavailable"),
            request_count = self.deadline.request_count(),
            duration_ms = self.started.elapsed().as_millis() as u64,
            classification,
            "dashboard operation completed"
        );
    }
}

impl Drop for OperationTrace {
    fn drop(&mut self) {
        if !self.completed {
            self.log(if std::thread::panicking() {
                "panicked"
            } else {
                "cancelled"
            });
        }
    }
}

impl DashboardOperations {
    /// Wrap a working dashboard REST adapter.
    pub fn new(client: Arc<dyn DashboardClient>) -> Self {
        Self { client: Ok(client) }
    }

    /// Operations that report `error` on every call.
    pub fn unavailable(error: DashboardError) -> Self {
        Self { client: Err(error) }
    }

    /// The REST profile the adapter speaks, when it is available.
    #[cfg(test)]
    pub(crate) fn api_version(&self) -> Option<ApiVersion> {
        self.client.as_ref().ok().map(|client| client.api_version())
    }

    fn client(&self) -> Result<&Arc<dyn DashboardClient>, DashboardError> {
        self.client.as_ref().map_err(Clone::clone)
    }

    async fn with_operation<T, F, Fut>(
        &self,
        operation: &'static str,
        run: F,
    ) -> Result<T, DashboardError>
    where
        F: FnOnce(RequestDeadline) -> Fut,
        Fut: Future<Output = Result<T, DashboardError>>,
    {
        let mut trace = OperationTrace::new(self, operation);
        let result = run(trace.deadline.clone()).await;
        trace.record(&result);
        result
    }

    /// Visible teams of a project, in upstream order.
    ///
    /// The page is fetched as `limit + 1` upstream items so the continuation is
    /// known without inventing a total (spec §«PageInput»).
    pub async fn list_teams(
        &self,
        params: ListTeamsParams,
    ) -> Result<ListTeamsResult, DashboardError> {
        self.with_operation("list_teams", |deadline| async move {
            let page = PageInput::from_options(params.offset, params.limit)?;
            let client = self.client()?;
            let project = self
                .resolve_project(&params.project, deadline.clone())
                .await?;
            let upstream = client
                .list_teams(
                    &project.id,
                    page.limit as u32 + 1,
                    page.offset as u32,
                    deadline,
                )
                .await?;
            let mut teams: Vec<TeamSummary> = upstream
                .into_iter()
                .map(|team| {
                    Ok(TeamSummary {
                        id: observed_guid(&team.id, "team_id")?,
                        name: team.name,
                    })
                })
                .collect::<Result<Vec<_>, DashboardError>>()?;
            // The upstream call already applied the offset, so the extra row only
            // answers "is there another page".
            let has_next = teams.len() > page.limit;
            teams.truncate(page.limit);
            let next_offset = if has_next {
                let next = page.offset.checked_add(page.limit).ok_or_else(|| {
                    DashboardError::new(
                        DashboardReason::ResponseTooLarge,
                        "the next team page offset exceeds the supported range",
                    )
                })?;
                if next > PageInput::MAX_OFFSET {
                    return Err(DashboardError::new(
                        DashboardReason::ResponseTooLarge,
                        format!("the list continues past offset {next}"),
                    ));
                }
                Some(next)
            } else {
                None
            };
            Ok(ListTeamsResult {
                project,
                teams: Page {
                    items: teams,
                    offset: page.offset,
                    limit: page.limit,
                    next_offset,
                    total: None,
                },
            })
        })
        .await
    }

    /// Dashboards visible in a project, filtered and sorted, then paged.
    pub async fn list_dashboards(
        &self,
        params: ListDashboardsParams,
    ) -> Result<ListDashboardsResult, DashboardError> {
        self.with_operation("list_dashboards", |deadline| async move {
            let page = PageInput::from_options(params.offset, params.limit)?;
            let scope_kind = params.scope_kind.unwrap_or_default();
            let team_id = match (&params.team_id, scope_kind) {
                (Some(team_id), ScopeKind::Team) => Some(canonical_guid(team_id, "team_id")?),
                (Some(_), _) => {
                    return Err(DashboardError::invalid_input(
                        "team_id",
                        "is only valid with scope_kind \"team\"",
                    ));
                }
                (None, _) => None,
            };
            let name_contains = match params.name_contains.as_deref() {
                Some(text) => {
                    Some(validated_text(text, "name_contains", MAX_NAME_CHARS)?.to_lowercase())
                }
                None => None,
            };

            let client = self.client()?;
            let project = self
                .resolve_project(&params.project, deadline.clone())
                .await?;
            let directory = client.list_dashboards(&project.id, deadline).await?;

            let mut summaries: Vec<DashboardSummary> = directory
                .iter()
                .map(|dashboard| {
                    observed_scope(&project.id, dashboard).map(|scope| (dashboard, scope))
                })
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter(|(dashboard, scope)| {
                    scope_kind_matches(scope_kind, team_id.as_deref(), scope)
                        && match &name_contains {
                            Some(needle) => dashboard.name.to_lowercase().contains(needle),
                            None => true,
                        }
                })
                .map(|(dashboard, scope)| {
                    Ok(DashboardSummary {
                        scope,
                        dashboard_id: observed_guid(&dashboard.id, "dashboard_id")?,
                        name: dashboard.name.clone(),
                        description: dashboard.description.clone(),
                        web_url: dashboard.web_url.clone(),
                    })
                })
                .collect::<Result<Vec<_>, DashboardError>>()?;
            summaries.sort_by(|left, right| {
                left.name
                    .to_lowercase()
                    .cmp(&right.name.to_lowercase())
                    .then_with(|| left.dashboard_id.cmp(&right.dashboard_id))
            });

            let total = summaries.len();
            Ok(ListDashboardsResult {
                project,
                dashboards: page.page(summaries, Some(total))?,
            })
        })
        .await
    }

    /// One dashboard with a page of its widget layout.
    pub async fn get_dashboard(
        &self,
        params: GetDashboardParams,
    ) -> Result<GetDashboardResult, DashboardError> {
        self.with_operation("get_dashboard", |deadline| async move {
            let page = PageInput::from_options(params.offset, params.limit)?;
            let scope = params.scope.canonical()?;
            let dashboard_id = canonical_guid(&params.dashboard_id, "dashboard_id")?;
            let client = self.client()?;

            let wire = self
                .load_scoped_dashboard(&scope, &dashboard_id, deadline.clone())
                .await?;

            let mut widgets = self.full_widgets(&scope, &wire, deadline).await?;
            widgets.sort_by_key(widget_order_key);
            let widget_count = widgets.len();

            let mut dashboard = dashboard_from_record(&scope, &wire);
            dashboard.widget_count = Some(widget_count);
            dashboard.delete_revision = delete_revision_token(
                client.collection_base(),
                &scope,
                &dashboard_id,
                &wire,
                &widgets,
            );

            let summaries: Vec<WidgetSummary> = widgets
                .iter()
                .map(|widget| widget_summary(&scope, &dashboard_id, widget))
                .collect();

            Ok(GetDashboardResult {
                dashboard,
                widgets: page.page(summaries, Some(widget_count))?,
            })
        })
        .await
    }

    /// The widget catalog of a project, filtered, sorted and paged.
    pub async fn list_dashboard_widget_types(
        &self,
        params: ListDashboardWidgetTypesParams,
    ) -> Result<ListDashboardWidgetTypesResult, DashboardError> {
        self.with_operation("list_dashboard_widget_types", |deadline| async move {
            let page = PageInput::from_options(params.offset, params.limit)?;
            let project_id = canonical_guid(&params.project_id, "project_id")?;
            let search = match params.search.as_deref() {
                Some(text) => Some(validated_text(text, "search", MAX_NAME_CHARS)?.to_lowercase()),
                None => None,
            };
            let include_unavailable = params.include_unavailable.unwrap_or(false);

            let client = self.client()?;
            let catalog = client.get_widget_types(&project_id, deadline).await?;

            let mut types: Vec<WidgetType> = catalog
                .iter()
                .filter(|entry| {
                    include_unavailable
                        || (entry.visible == Some(true) && entry.enabled == Some(true))
                })
                .filter(|entry| match &search {
                    Some(needle) => entry.name.to_lowercase().contains(needle),
                    None => true,
                })
                .map(|entry| {
                    validate_catalog_sizes(entry)?;
                    Ok(widget_type_from_record(entry))
                })
                .collect::<Result<Vec<_>, DashboardError>>()?;
            // Unresolved entries (no global contribution ID) sort last on a name
            // tie, so a writable type is always the first suggestion.
            types.sort_by(|left, right| {
                left.name
                    .to_lowercase()
                    .cmp(&right.name.to_lowercase())
                    .then_with(|| {
                        left.contribution_id
                            .is_none()
                            .cmp(&right.contribution_id.is_none())
                    })
                    .then_with(|| {
                        left.contribution_id
                            .as_deref()
                            .unwrap_or_default()
                            .to_ascii_lowercase()
                            .cmp(
                                &right
                                    .contribution_id
                                    .as_deref()
                                    .unwrap_or_default()
                                    .to_ascii_lowercase(),
                            )
                    })
            });

            let total = types.len();
            Ok(ListDashboardWidgetTypesResult {
                project_id,
                widget_types: page.page(types, Some(total))?,
            })
        })
        .await
    }

    /// One widget, with its settings only when explicitly requested.
    pub async fn get_dashboard_widget(
        &self,
        params: GetDashboardWidgetParams,
    ) -> Result<GetDashboardWidgetResult, DashboardError> {
        self.with_operation("get_dashboard_widget", |deadline| async move {
            let scope = params.scope.canonical()?;
            let dashboard_id = canonical_guid(&params.dashboard_id, "dashboard_id")?;
            let widget_id = canonical_guid(&params.widget_id, "widget_id")?;
            let include_settings = params.include_settings.unwrap_or(false);

            // The parent dashboard is read first: a widget is only addressable in a
            // verified scope, and its revision belongs to that dashboard.
            self.load_scoped_dashboard(&scope, &dashboard_id, deadline.clone())
                .await?;

            let wire = self
                .load_widget(&scope, &dashboard_id, &widget_id, deadline)
                .await?;

            validate_widget_record(&wire, include_settings)?;
            let widget = widget_from_record(&scope, &dashboard_id, &wire, include_settings);
            if let Some(Some(settings)) = &widget.settings
                && settings.len() > MAX_SETTINGS_BYTES
            {
                return Err(DashboardError::new(
                    DashboardReason::ResponseTooLarge,
                    format!(
                        "the widget settings exceed {MAX_SETTINGS_BYTES} bytes; read them without include_settings"
                    ),
                ));
            }
            Ok(GetDashboardWidgetResult { widget })
        })
        .await
    }

    /// Create an empty dashboard in the addressed scope.
    ///
    /// A team is verified through Core before the POST, so a mistyped team fails
    /// without creating anything. The widget collection is created by Azure
    /// DevOps, never by this call.
    pub async fn create_dashboard(
        &self,
        params: CreateDashboardParams,
    ) -> Result<CreateDashboardResult, DashboardError> {
        self.with_operation("create_dashboard", |deadline| async move {
            let scope = params.scope.canonical()?;
            let name = validated_name(&params.name)?;
            let description = match params.description.as_deref() {
                Some(description) => Some(validated_description(description)?),
                None => None,
            };
            let refresh_interval = if params.refresh_enabled.unwrap_or(false) {
                DEFAULT_REFRESH_MINUTES
            } else {
                0
            };

            let client = self.client()?;

            if let Scope::Team {
                project_id,
                team_id,
            } = &scope
            {
                // A team the token cannot see is reported as an unverified scope,
                // not as a missing object: the action is the same for the caller.
                let team = client
                    .get_team(project_id, team_id, deadline.clone())
                    .await
                    .map_err(|error| {
                        let mapped: DashboardError = error.into();
                        if mapped.reason == DashboardReason::NotFound {
                            DashboardError::scope_unverified(format!(
                                "team {team_id} is not visible in project {project_id}"
                            ))
                        } else {
                            mapped
                        }
                    })?;
                if !team.id.eq_ignore_ascii_case(team_id) {
                    return Err(DashboardError::scope_unverified(format!(
                        "team {team_id} was not reported for this project"
                    )));
                }
            }

            let mut body = CreateDashboardRequest::new(name, refresh_interval);
            if let Some(description) = description {
                body = body.with_description(description);
            }

            match client
                .create_dashboard(&scope.to_client(), &body, deadline)
                .await
                .map_err(write_error)?
            {
                Mutation::Applied(wire) => {
                    if !create_response_matches(&scope, &wire)
                        || canonical_guid(&wire.id, "dashboard_id").is_err()
                    {
                        return Err(applied_without_usable_result("create_dashboard"));
                    }
                    Ok(CreateDashboardResult {
                        dashboard: dashboard_from_record(&scope, &wire),
                    })
                }
                Mutation::AppliedWithoutResult => {
                    Err(applied_without_usable_result("create_dashboard"))
                }
            }
        })
        .await
    }

    /// Change dashboard metadata at an observed revision.
    ///
    /// The write is based on the revision the caller read, so the ETag check
    /// happens before the PUT and a stale revision is never silently retried
    /// against a newer one.
    pub async fn update_dashboard(
        &self,
        params: UpdateDashboardParams,
    ) -> Result<UpdateDashboardResult, DashboardError> {
        self.with_operation("update_dashboard", |deadline| async move {
            let scope = params.scope.canonical()?;
            let dashboard_id = canonical_guid(&params.dashboard_id, "dashboard_id")?;
            let expected = validated_token(&params.expected_revision, "expected_revision")?;
            if params.changes.is_empty() {
                return Err(DashboardError::invalid_input(
                    "changes",
                    "must change at least one of name, description or refresh_enabled",
                ));
            }

            let client = self.client()?;
            let observed = self
                .load_scoped_dashboard(&scope, &dashboard_id, deadline.clone())
                .await?;
            let Some(observed_revision) = observed.revision.as_deref() else {
                return Err(DashboardError::new(
                    DashboardReason::RevisionUnavailable,
                    "the server did not report a dashboard revision, so the metadata update cannot be guarded against concurrent changes",
                )
                .with_hint("Read a dashboard representation that includes its revision, then retry.")
                .with_write_outcome(DashboardWriteOutcome::NotApplied));
            };
            if observed_revision != expected {
                return Err(DashboardError::new(
                    DashboardReason::RevisionConflict,
                    format!("the dashboard changed after revision {expected}"),
                )
                .with_write_outcome(DashboardWriteOutcome::NotApplied));
            }
            let current = UpdateDashboardMetadataRequest::from_observed(&observed);
            let mut body = current.clone();
            if let Some(name) = params.changes.name.as_deref() {
                body = body.with_name(validated_name(name)?);
            }
            if let Some(description) = params.changes.description.as_deref() {
                body = body.with_description(validated_description(description)?);
            }
            if let Some(refresh_enabled) = params.changes.refresh_enabled {
                // Turning refresh on keeps a positive interval the dashboard
                // already had, otherwise it asks for the documented default.
                let interval = if refresh_enabled {
                    match observed.refresh {
                        Some(RefreshInterval::EveryMinutes(minutes)) => minutes,
                        _ => DEFAULT_REFRESH_MINUTES,
                    }
                } else {
                    0
                };
                body = body.with_refresh_interval_minutes(interval);
            }

            if body == current {
                return Ok(UpdateDashboardResult {
                    dashboard: dashboard_from_record(&scope, &observed),
                    changed: false,
                });
            }
            if body.refresh_interval_minutes.is_none() {
                return Err(DashboardError::new(
                    DashboardReason::UnsupportedOperation,
                    "the server did not report refreshInterval, so a metadata replacement cannot safely preserve it",
                )
                .with_hint(
                    "Read a dashboard representation that includes refreshInterval, or explicitly set refresh_enabled.",
                ));
            }

            match client
                .replace_dashboard_metadata(&scope.to_client(), &dashboard_id, &body, deadline)
                .await
                .map_err(write_error)?
            {
                Mutation::Applied(wire) => {
                    if !wire.id.eq_ignore_ascii_case(&dashboard_id)
                        || !matches!(
                            observed_scope(scope.project_id(), &wire),
                            Ok(observed) if observed == scope
                        )
                    {
                        return Err(applied_without_usable_result("replace_dashboard_metadata"));
                    }
                    Ok(UpdateDashboardResult {
                        dashboard: dashboard_from_record(&scope, &wire),
                        changed: true,
                    })
                }
                Mutation::AppliedWithoutResult => {
                    Err(applied_without_usable_result("replace_dashboard_metadata"))
                }
            }
        })
        .await
    }

    /// Delete a dashboard after re-reading its full snapshot.
    ///
    /// The token covers the dashboard revision and every widget revision, so a
    /// widget added on a page the caller never saw still blocks the delete.
    pub async fn delete_dashboard(
        &self,
        params: DeleteDashboardParams,
    ) -> Result<DeleteDashboardResult, DashboardError> {
        self.with_operation("delete_dashboard", |deadline| async move {
            let scope = params.scope.canonical()?;
            let dashboard_id = canonical_guid(&params.dashboard_id, "dashboard_id")?;
            let expected =
                validated_token(&params.expected_delete_revision, "expected_delete_revision")?;
            let confirm_name = validated_confirm_name(&params.confirm_name)?;

            let client = self.client()?;
            let observed = self
                .load_scoped_dashboard(&scope, &dashboard_id, deadline.clone())
                .await?;
            let widgets = self
                .full_widgets(&scope, &observed, deadline.clone())
                .await?;

            let token = delete_revision_token(
                client.collection_base(),
                &scope,
                &dashboard_id,
                &observed,
                &widgets,
            )
            .ok_or_else(|| {
                DashboardError::new(
                    DashboardReason::RevisionUnavailable,
                    "the dashboard or one of its widgets reports no revision",
                )
            })?;
            if observed.name != confirm_name {
                return Err(DashboardError::new(
                    DashboardReason::ConfirmationRequired,
                    format!(
                        "the dashboard is named {:?}, which is not the name that was confirmed",
                        observed.name
                    ),
                )
                .with_write_outcome(DashboardWriteOutcome::NotApplied));
            }
            if token != expected {
                return Err(DashboardError::new(
                    DashboardReason::RevisionConflict,
                    "the dashboard or its widgets changed after the snapshot was read",
                )
                .with_write_outcome(DashboardWriteOutcome::NotApplied));
            }

            client
                .delete_dashboard(&scope.to_client(), &dashboard_id, deadline)
                .await
                .map_err(write_error)?;
            Ok(DeleteDashboardResult {
                dashboard: DashboardRef {
                    scope,
                    dashboard_id,
                },
                name: observed.name,
                observed_widget_count: widgets.len(),
                deleted: true,
            })
        })
        .await
    }

    /// Add one catalog widget at fixed coordinates.
    ///
    /// The dashboard and the catalog are read concurrently inside one deadline;
    /// the grid and the size come from that snapshot, so a collision is refused
    /// before the POST.
    pub async fn add_dashboard_widget(
        &self,
        params: AddDashboardWidgetParams,
    ) -> Result<AddDashboardWidgetResult, DashboardError> {
        self.with_operation("add_dashboard_widget", |deadline| async move {
            let scope = params.scope.canonical()?;
            let dashboard_id = canonical_guid(&params.dashboard_id, "dashboard_id")?;
            let name = validated_name(&params.name)?;
            let contribution_id = validated_token(&params.contribution_id, "contribution_id")?;
            validate_position(params.position)?;
            validate_size(params.size)?;
            let (settings, settings_version) = match params.configuration {
                None | Some(AddWidgetConfiguration::Default) => (None, None),
                Some(AddWidgetConfiguration::Opaque {
                    settings,
                    settings_version,
                }) => {
                    validate_settings(&settings)?;
                    if let Some(version) = &settings_version {
                        version.validate()?;
                    }
                    (Some(settings), settings_version)
                }
            };

            let client = self.client()?;

            // Independent reads: one deadline, two requests in flight.
            let (dashboard, catalog) = tokio::join!(
                self.load_scoped_dashboard(&scope, &dashboard_id, deadline.clone()),
                client.get_widget_types(scope.project_id(), deadline.clone()),
            );
            let dashboard = dashboard?;
            let catalog = catalog?;

            let widget_type = catalog
                .iter()
                .find(|entry| {
                    entry
                        .contribution_id
                        .as_deref()
                        .is_some_and(|id| id == contribution_id)
                })
                .ok_or_else(|| {
                    DashboardError::new(
                        DashboardReason::WidgetTypeUnavailable,
                        format!("the catalog does not offer widget type {contribution_id}"),
                    )
                })?;
            if widget_type.visible != Some(true) || widget_type.enabled != Some(true) {
                return Err(DashboardError::new(
                    DashboardReason::WidgetTypeUnavailable,
                    format!("widget type {contribution_id} is not offered as available"),
                ));
            }
            let allowed = widget_type
                .allowed_sizes
                .iter()
                .any(|size| size.rows == params.size.rows && size.columns == params.size.columns);
            if !allowed {
                return Err(DashboardError::new(
                    DashboardReason::WidgetTypeUnavailable,
                    format!(
                        "widget type {contribution_id} does not accept {}x{} cells",
                        params.size.rows, params.size.columns
                    ),
                ));
            }

            let widgets = self
                .full_widgets(&scope, &dashboard, deadline.clone())
                .await?;
            if rect_conflicts(&widgets, params.position, params.size, None)? {
                return Err(layout_conflict(params.position, params.size));
            }

            let body = AddWidgetRequest {
                name,
                contribution_id,
                position: params.position.into(),
                size: params.size.into(),
                settings,
                settings_version: settings_version.map(|version| SettingsFormatVersion {
                    major: version.major,
                    minor: version.minor,
                    patch: version.patch,
                }),
            };

            match client
                .create_widget(&scope.to_client(), &dashboard_id, &body, deadline)
                .await
                .map_err(write_error)?
            {
                Mutation::Applied(wire) => {
                    if validate_widget_record(&wire, false).is_err() {
                        return Err(applied_without_usable_result("create_widget"));
                    }
                    Ok(AddDashboardWidgetResult {
                        widget: widget_summary(&scope, &dashboard_id, &wire),
                    })
                }
                Mutation::AppliedWithoutResult => {
                    Err(applied_without_usable_result("create_widget"))
                }
            }
        })
        .await
    }

    /// Rename, move, resize or reconfigure one widget at an observed revision.
    pub async fn update_dashboard_widget(
        &self,
        params: UpdateDashboardWidgetParams,
    ) -> Result<UpdateDashboardWidgetResult, DashboardError> {
        self.with_operation("update_dashboard_widget", |deadline| async move {
            let scope = params.scope.canonical()?;
            let dashboard_id = canonical_guid(&params.dashboard_id, "dashboard_id")?;
            let widget_id = canonical_guid(&params.widget_id, "widget_id")?;
            let expected = validated_token(&params.expected_revision, "expected_revision")?;
            if params.changes.is_empty() {
                return Err(DashboardError::invalid_input(
                    "changes",
                    "must change at least one of name, position, size or configuration",
                ));
            }
            if let Some(position) = params.changes.position {
                validate_position(position)?;
            }
            if let Some(size) = params.changes.size {
                validate_size(size)?;
            }
            let configuration = match params.changes.configuration {
                None => None,
                Some(UpdateWidgetConfiguration::Opaque {
                    settings,
                    settings_version,
                }) => {
                    let WidgetSettingsInput::Value(settings) = settings else {
                        return Err(DashboardError::new(
                            DashboardReason::UnsupportedConfiguration,
                            "Azure DevOps ignores a null settings payload, so the settings cannot be cleared here",
                        )
                        .with_hint(
                            "Clear or replace the settings in the web interface, or pass a full settings payload with --settings-file.",
                        ));
                    };
                    validate_settings(&settings)?;
                    if let Some(version) = settings_version.as_ref() {
                        version.validate()?;
                    }
                    Some((settings, settings_version))
                }
            };

            let client = self.client()?;
            let dashboard = self
                .load_scoped_dashboard(&scope, &dashboard_id, deadline.clone())
                .await?;
            let observed = self
                .load_widget(&scope, &dashboard_id, &widget_id, deadline.clone())
                .await?;
            validate_widget_record(&observed, false)?;
            // The dashboard ETag may accompany a layout patch for profiles that
            // require it, but it never substitutes for the widget's own revision.
            let current = observed.revision.as_deref().ok_or_else(|| {
                DashboardError::new(
                    DashboardReason::RevisionUnavailable,
                    format!("widget {widget_id} reports no revision"),
                )
            })?;
            if current != expected {
                return Err(DashboardError::new(
                    DashboardReason::RevisionConflict,
                    format!("the widget changed after revision {expected}"),
                )
                .with_write_outcome(DashboardWriteOutcome::NotApplied));
            }

            let name = match params.changes.name.as_deref() {
                Some(name) => validated_name(name)?,
                None => observed.name.clone(),
            };
            let position = params.changes.position.map(GridPosition::from).or(observed.position);
            let size = params.changes.size.map(WidgetSize::from).or(observed.size);
            let size_changed = size != observed.size;
            let layout_changed = position != observed.position || size_changed;
            let settings_version = configuration.as_ref().and_then(|(_, version)| {
                version.as_ref().map(|version| SettingsFormatVersion {
                    major: version.major,
                    minor: version.minor,
                    patch: version.patch,
                })
            });
            let configuration_changed = configuration.as_ref().is_some_and(|(settings, _)| {
                !matches!(&observed.settings, Explicit::Value(current) if current == settings)
                    || settings_version.is_some_and(|version| observed.settings_version != Some(version))
            });
            if name == observed.name && !layout_changed && !configuration_changed {
                return Ok(UpdateDashboardWidgetResult {
                    widget: widget_summary(&scope, &dashboard_id, &observed),
                    changed: false,
                });
            }

            let (Some(position), Some(size)) = (position, size) else {
                return Err(DashboardError::invalid_input(
                    "position",
                    "the widget reports no position or size, so the server cannot accept a patch",
                ));
            };

            if layout_changed {
                let position = Position::from(position);
                let size = Size::from(size);
                let widgets = self
                    .full_widgets(&scope, &dashboard, deadline.clone())
                    .await?;
                if rect_conflicts(&widgets, position, size, Some(&widget_id))? {
                    return Err(layout_conflict(position, size));
                }
                if size_changed {
                    let catalog = client
                        .get_widget_types(scope.project_id(), deadline.clone())
                        .await?;
                    let allowed = observed.contribution_id.as_deref().is_some_and(|wanted| {
                        catalog.iter().any(|entry| {
                            entry.contribution_id.as_deref() == Some(wanted)
                                && entry.allowed_sizes.iter().any(|allowed| {
                                    allowed.rows == size.rows && allowed.columns == size.columns
                                })
                        })
                    });
                    if !allowed {
                        return Err(DashboardError::new(
                            DashboardReason::WidgetTypeUnavailable,
                            format!(
                                "this widget type does not accept {}x{} cells",
                                size.rows, size.columns
                            ),
                        ));
                    }
                }
            }

            let contribution_id = observed.contribution_id.clone().ok_or_else(|| {
                DashboardError::new(
                    DashboardReason::UnsupportedOperation,
                    format!("widget {widget_id} reports no contributionId, so it cannot be patched"),
                )
                .with_hint("Use the web interface to edit this widget.")
            })?;
            let mut patch = UpdateWidgetRequest::from_observed(
                observed.revision.clone(),
                name,
                contribution_id,
                position,
                size,
            )
            .with_dashboard_revision(dashboard.revision.clone());
            if let Some((settings, _)) = configuration {
                patch.settings = Some(settings);
                patch.settings_version = settings_version;
            }

            match client
                .patch_widget(
                    &scope.to_client(),
                    &dashboard_id,
                    &widget_id,
                    &patch,
                    deadline,
                )
                .await
                .map_err(write_error)?
            {
                Mutation::Applied(wire) => {
                    if !wire.id.eq_ignore_ascii_case(&widget_id)
                        || validate_widget_record(&wire, false).is_err()
                    {
                        return Err(applied_without_usable_result("patch_widget"));
                    }
                    Ok(UpdateDashboardWidgetResult {
                        widget: widget_summary(&scope, &dashboard_id, &wire),
                        changed: true,
                    })
                }
                Mutation::AppliedWithoutResult => Err(applied_without_usable_result("patch_widget")),
            }
        })
        .await
    }

    /// Remove one widget after confirming its revision and exact name.
    pub async fn delete_dashboard_widget(
        &self,
        params: DeleteDashboardWidgetParams,
    ) -> Result<DeleteDashboardWidgetResult, DashboardError> {
        self.with_operation("delete_dashboard_widget", |deadline| async move {
            let scope = params.scope.canonical()?;
            let dashboard_id = canonical_guid(&params.dashboard_id, "dashboard_id")?;
            let widget_id = canonical_guid(&params.widget_id, "widget_id")?;
            let expected = validated_token(&params.expected_revision, "expected_revision")?;
            let confirm_name = validated_confirm_name(&params.confirm_name)?;

            let client = self.client()?;
            self.load_scoped_dashboard(&scope, &dashboard_id, deadline.clone())
                .await?;
            let observed = self
                .load_widget(&scope, &dashboard_id, &widget_id, deadline.clone())
                .await?;
            let observed_etag = observed.revision.clone().ok_or_else(|| {
                DashboardError::new(
                    DashboardReason::RevisionUnavailable,
                    format!("widget {widget_id} reports no revision"),
                )
            })?;
            if observed.name != confirm_name {
                return Err(DashboardError::new(
                    DashboardReason::ConfirmationRequired,
                    format!(
                        "the widget is named {:?}, which is not the name that was confirmed",
                        observed.name
                    ),
                )
                .with_write_outcome(DashboardWriteOutcome::NotApplied));
            }
            if observed_etag != expected {
                return Err(DashboardError::new(
                    DashboardReason::RevisionConflict,
                    format!("the widget changed after revision {expected}"),
                )
                .with_write_outcome(DashboardWriteOutcome::NotApplied));
            }

            client
                .delete_widget(&scope.to_client(), &dashboard_id, &widget_id, deadline)
                .await
                .map_err(write_error)?;
            Ok(DeleteDashboardWidgetResult {
                widget: WidgetRef {
                    scope,
                    dashboard_id,
                    widget_id,
                },
                name: observed.name,
                deleted: true,
            })
        })
        .await
    }

    // -- shared helpers for the mutation tasks -------------------------------

    /// Resolve a project name or GUID to its canonical reference.
    async fn resolve_project(
        &self,
        selector: &str,
        deadline: RequestDeadline,
    ) -> Result<ProjectRef, DashboardError> {
        let selector = validated_text(selector, "project", MAX_NAME_CHARS)?;
        let project = self.client()?.get_project(&selector, deadline).await?;
        let id = observed_guid(&project.id, "project_id")?;
        Ok(ProjectRef {
            id,
            name: project.name,
        })
    }

    async fn load_scoped_dashboard(
        &self,
        scope: &Scope,
        dashboard_id: &str,
        deadline: RequestDeadline,
    ) -> Result<DashboardRecord, DashboardError> {
        let dashboard = self
            .client()?
            .get_dashboard(&scope.to_client(), dashboard_id, deadline.clone())
            .await?;
        if !dashboard.id.eq_ignore_ascii_case(dashboard_id) {
            return Err(DashboardError::scope_unverified(format!(
                "the dashboard read at {dashboard_id} reported a different id"
            )));
        }
        self.confirm_dashboard_scope(scope, &dashboard, deadline)
            .await?;
        Ok(dashboard)
    }

    /// Fetch a widget after the caller has verified its parent dashboard.
    async fn load_widget(
        &self,
        scope: &Scope,
        dashboard_id: &str,
        widget_id: &str,
        deadline: RequestDeadline,
    ) -> Result<WidgetRecord, DashboardError> {
        let widget = self
            .client()?
            .get_widget(&scope.to_client(), dashboard_id, widget_id, deadline)
            .await?;
        if !widget.id.eq_ignore_ascii_case(widget_id) {
            return Err(DashboardError::new(
                DashboardReason::NotFound,
                format!("the dashboard {dashboard_id} does not report widget {widget_id}"),
            ));
        }
        Ok(widget)
    }

    /// Confirm that a dashboard belongs to the scope the caller named.
    ///
    /// The payload decides when it reports a scope; otherwise the project
    /// directory decides, which the spec allows. A team scope additionally
    /// requires the dashboard's group to be that team.
    async fn confirm_dashboard_scope(
        &self,
        scope: &Scope,
        dashboard: &DashboardRecord,
        deadline: RequestDeadline,
    ) -> Result<(), DashboardError> {
        let scope_mismatch = || {
            DashboardError::scope_unverified(format!(
                "dashboard {} is not a {} dashboard of the addressed scope",
                dashboard.id,
                scope.kind_str()
            ))
        };
        if dashboard.scope_kind.is_some() {
            return (observed_scope(scope.project_id(), dashboard)? == *scope)
                .then_some(())
                .ok_or_else(scope_mismatch);
        }

        if let Some(group) = dashboard
            .team_id
            .as_deref()
            .filter(|group| !is_nil_guid(group))
            && !scope
                .team_id()
                .is_some_and(|team_id| group.eq_ignore_ascii_case(team_id))
        {
            return Err(scope_mismatch());
        }
        let directory = self
            .client()?
            .list_dashboards(scope.project_id(), deadline)
            .await?;
        let entry = directory
            .iter()
            .find(|entry| entry.id.eq_ignore_ascii_case(&dashboard.id))
            .ok_or_else(|| {
                DashboardError::scope_unverified(format!(
                    "the project directory does not list dashboard {}",
                    dashboard.id
                ))
            })?;
        (observed_scope(scope.project_id(), entry)? == *scope)
            .then_some(())
            .ok_or_else(scope_mismatch)
    }

    /// The complete widget collection of a dashboard.
    ///
    /// The embedded collection is authoritative when present; only its absence
    /// costs an extra read. A failed read is an error: an empty layout is never
    /// substituted for "we could not read it".
    async fn full_widgets(
        &self,
        scope: &Scope,
        dashboard: &DashboardRecord,
        deadline: RequestDeadline,
    ) -> Result<Vec<WidgetRecord>, DashboardError> {
        let widgets = match &dashboard.widgets {
            Some(widgets) => widgets.clone(),
            None => {
                self.client()?
                    .get_widgets(&scope.to_client(), &dashboard.id, deadline)
                    .await?
            }
        };
        for widget in &widgets {
            validate_widget_record(widget, false)?;
        }
        Ok(widgets)
    }
}

/// Whether a create response confirms the scope that was requested.
///
/// A Server's POST answer reports `dashboardScope` but leaves `groupId` empty
/// even for a team dashboard (observed on Server 2020), so the group is only
/// compared when the response carries one.
fn create_response_matches(scope: &Scope, wire: &DashboardRecord) -> bool {
    match scope {
        Scope::Project { .. } => {
            matches!(wire.scope_kind, Some(DashboardScopeKind::Project) | None)
                && wire.team_id.as_deref().is_none_or(is_nil_guid)
        }
        Scope::Team { team_id, .. } => {
            if wire.scope_kind != Some(DashboardScopeKind::Team) {
                return false;
            }
            match wire.team_id.as_deref() {
                Some(group) => group.eq_ignore_ascii_case(team_id),
                None => true,
            }
        }
    }
}

/// The scope a dashboard payload reports.
///
/// `dashboardScope` decides when present. An older server may omit it, and then
/// only a real group distinguishes a team dashboard. A team marker without a
/// usable group is ambiguous and returns `scope_unverified`; the implementation
/// does not guess project scope before any write.
fn observed_scope(project_id: &str, dashboard: &DashboardRecord) -> Result<Scope, DashboardError> {
    let project_id = project_id.to_ascii_lowercase();
    let group_id = dashboard
        .team_id
        .as_deref()
        .filter(|value| !is_nil_guid(value))
        .map(|value| {
            canonical_guid(value, "team_id")
                .map_err(|_| DashboardError::scope_unverified("dashboard has an invalid group id"))
        })
        .transpose()?;
    match (&dashboard.scope_kind, group_id) {
        (Some(DashboardScopeKind::Project), None) => Ok(Scope::Project { project_id }),
        (Some(DashboardScopeKind::Team) | None, Some(team_id)) => Ok(Scope::Team {
            project_id,
            team_id,
        }),
        (None, None) if dashboard.team_id.as_deref().is_some_and(is_nil_guid) => {
            Ok(Scope::Project { project_id })
        }
        _ => Err(DashboardError::scope_unverified(
            "dashboard reports an unknown or incomplete scope",
        )),
    }
}

fn is_nil_guid(value: &str) -> bool {
    value.eq_ignore_ascii_case("00000000-0000-0000-0000-000000000000")
}

fn scope_kind_matches(kind: ScopeKind, team_id: Option<&str>, scope: &Scope) -> bool {
    match (kind, scope) {
        (ScopeKind::All, _) => true,
        (ScopeKind::Project, Scope::Project { .. }) => true,
        (
            ScopeKind::Team,
            Scope::Team {
                team_id: observed, ..
            },
        ) => match team_id {
            Some(team_id) => observed == team_id,
            None => true,
        },
        _ => false,
    }
}

/// The refresh interval requested when refresh is turned on and no positive
/// interval is already stored (spec: five minutes).
const DEFAULT_REFRESH_MINUTES: i64 = 5;

/// A failed dispatch of a write, with the outcome the operations layer knows
/// from context.
///
/// The REST adapter classifies every write failure, so this only fills a gap a
/// different `DashboardClient` implementation might leave: a refusal is a
/// definitive "not applied", a lost answer stays unknown.
fn write_error(error: azure_devops_client::dashboard::DashboardClientError) -> DashboardError {
    let mapped: DashboardError = error.into();
    if mapped.write_outcome.is_some() {
        return mapped;
    }
    match mapped.reason {
        DashboardReason::WriteOutcomeUnknown
        | DashboardReason::WriteResultUnavailable
        | DashboardReason::UpstreamUnavailable => mapped,
        _ => mapped.with_write_outcome(DashboardWriteOutcome::NotApplied),
    }
}

/// A write that Azure DevOps applied but did not describe well enough to use.
fn applied_without_usable_result(operation: &str) -> DashboardError {
    DashboardError::new(
        DashboardReason::WriteResultUnavailable,
        format!("{operation} was applied, but Azure DevOps returned no usable representation"),
    )
    .with_write_outcome(DashboardWriteOutcome::Applied)
}

/// Validate a dashboard or widget name: trimmed, 1 to 128 characters.
fn validated_name(value: &str) -> Result<String, DashboardError> {
    let trimmed = value.trim();
    let length = value.chars().count();
    if trimmed.is_empty() || length > MAX_NAME_CHARS {
        return Err(DashboardError::invalid_input(
            "name",
            format!("must be non-empty and at most {MAX_NAME_CHARS} characters"),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(DashboardError::invalid_input(
            "name",
            "must not contain control characters",
        ));
    }
    Ok(trimmed.to_string())
}

/// Validate a description: up to 1024 characters, line breaks and tabs allowed.
fn validated_description(value: &str) -> Result<String, DashboardError> {
    if value.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(DashboardError::invalid_input(
            "description",
            format!("must be at most {MAX_DESCRIPTION_CHARS} characters"),
        ));
    }
    if value
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    {
        return Err(DashboardError::invalid_input(
            "description",
            "must not contain control characters other than line breaks and tabs",
        ));
    }
    Ok(value.to_string())
}

/// Validate an opaque revision token: 1 to 256 characters without controls.
fn validated_token(value: &str, field: &str) -> Result<String, DashboardError> {
    let length = value.chars().count();
    if length == 0 || length > 256 {
        return Err(DashboardError::invalid_input(
            field,
            "must be between 1 and 256 characters",
        ));
    }
    if value.chars().any(char::is_control) {
        return Err(DashboardError::invalid_input(
            field,
            "must not contain control characters",
        ));
    }
    Ok(value.to_string())
}

/// Validate the confirmation name. It is compared literally, so it is neither
/// trimmed nor case-folded.
fn validated_confirm_name(value: &str) -> Result<String, DashboardError> {
    let length = value.chars().count();
    if length == 0 || length > MAX_DESCRIPTION_CHARS {
        return Err(DashboardError::invalid_input(
            "confirm_name",
            format!("must be between 1 and {MAX_DESCRIPTION_CHARS} characters"),
        ));
    }
    if value.chars().any(char::is_control) {
        return Err(DashboardError::invalid_input(
            "confirm_name",
            "must not contain control characters",
        ));
    }
    Ok(value.to_string())
}

/// The grid cell range a widget occupies.
fn occupied_cells(widget: &WidgetRecord) -> Result<(i32, i32, i32, i32), DashboardError> {
    let position = widget.position.ok_or_else(|| {
        DashboardError::new(
            DashboardReason::LayoutConflict,
            format!("widget {} has no position", widget.id),
        )
    })?;
    let size = widget.size.ok_or_else(|| {
        DashboardError::new(
            DashboardReason::LayoutConflict,
            format!("widget {} has no size", widget.id),
        )
    })?;
    if size.rows <= 0 || size.columns <= 0 {
        return Err(DashboardError::new(
            DashboardReason::LayoutConflict,
            format!("widget {} has an invalid footprint", widget.id),
        ));
    }
    if position.row < 0 || position.column < 0 {
        return Err(DashboardError::new(
            DashboardReason::LayoutConflict,
            format!("widget {} has a negative grid coordinate", widget.id),
        ));
    }
    let row_end = position.row.checked_add(size.rows).ok_or_else(|| {
        DashboardError::new(
            DashboardReason::LayoutConflict,
            "widget row footprint overflows",
        )
    })?;
    let column_end = position.column.checked_add(size.columns).ok_or_else(|| {
        DashboardError::new(
            DashboardReason::LayoutConflict,
            "widget column footprint overflows",
        )
    })?;
    Ok((position.row, position.column, row_end, column_end))
}

/// True when the requested rectangle overlaps an existing widget.
///
/// Touching edges are allowed: two widgets may share a border.
fn rect_conflicts(
    widgets: &[WidgetRecord],
    position: Position,
    size: Size,
    exclude_widget: Option<&str>,
) -> Result<bool, DashboardError> {
    let row_end = position
        .row
        .checked_add(size.rows)
        .ok_or_else(|| DashboardError::invalid_input("position", "row footprint overflows"))?;
    let column_end = position
        .column
        .checked_add(size.columns)
        .ok_or_else(|| DashboardError::invalid_input("position", "column footprint overflows"))?;
    for widget in widgets {
        if exclude_widget.is_some_and(|id| widget.id.eq_ignore_ascii_case(id)) {
            continue;
        }
        let (row, column, row_stop, column_stop) = occupied_cells(widget)?;
        if position.row < row_stop
            && row < row_end
            && position.column < column_stop
            && column < column_end
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn layout_conflict(position: Position, size: Size) -> DashboardError {
    DashboardError::new(
        DashboardReason::LayoutConflict,
        format!(
            "cells {}-{} x {}-{} are already occupied",
            position.row,
            position.row + size.rows,
            position.column,
            position.column + size.columns
        ),
    )
}

fn validate_position(position: Position) -> Result<(), DashboardError> {
    if !position_is_valid(position) {
        return Err(DashboardError::invalid_input(
            "position",
            "row and column must be between 0 and 999",
        ));
    }
    Ok(())
}

fn validate_size(size: Size) -> Result<(), DashboardError> {
    if !size_is_valid(size) {
        return Err(DashboardError::invalid_input(
            "size",
            "rows and columns must be between 1 and 1000",
        ));
    }
    Ok(())
}

fn validate_settings(settings: &str) -> Result<(), DashboardError> {
    if settings.len() > MAX_SETTINGS_BYTES {
        return Err(DashboardError::invalid_input(
            "configuration.settings",
            format!("must be at most {MAX_SETTINGS_BYTES} bytes"),
        ));
    }
    Ok(())
}

fn validate_widget_record(
    record: &WidgetRecord,
    include_settings: bool,
) -> Result<(), DashboardError> {
    observed_guid(&record.id, "widget_id")?;
    if record
        .position
        .is_some_and(|position| !position_is_valid(Position::from(position)))
    {
        return Err(DashboardError::new(
            DashboardReason::UpstreamRejected,
            format!(
                "widget {} reported a position outside the supported grid",
                record.id
            ),
        ));
    }
    if record
        .size
        .is_some_and(|size| !size_is_valid(Size::from(size)))
    {
        return Err(DashboardError::new(
            DashboardReason::UpstreamRejected,
            format!(
                "widget {} reported a size outside the supported range",
                record.id
            ),
        ));
    }
    if include_settings
        && record.settings_version.is_some_and(|version| {
            SettingsVersion {
                major: version.major,
                minor: version.minor,
                patch: version.patch,
            }
            .validate()
            .is_err()
        })
    {
        return Err(DashboardError::new(
            DashboardReason::UpstreamRejected,
            format!(
                "widget {} reported a settings version outside the supported range",
                record.id
            ),
        ));
    }
    Ok(())
}

fn observed_guid(value: &str, field: &str) -> Result<String, DashboardError> {
    canonical_guid(value, field)
        .ok()
        .filter(|id| id.len() == value.len())
        .ok_or_else(|| {
            DashboardError::new(
                DashboardReason::UpstreamRejected,
                format!("Azure DevOps reported an invalid {field}"),
            )
        })
}

fn validate_catalog_sizes(record: &WidgetCatalogEntry) -> Result<(), DashboardError> {
    if record
        .allowed_sizes
        .iter()
        .copied()
        .map(Size::from)
        .any(|size| !size_is_valid(size))
    {
        return Err(DashboardError::new(
            DashboardReason::UpstreamRejected,
            "the widget catalog reported an allowed size outside the supported range",
        ));
    }
    Ok(())
}

fn position_is_valid(position: Position) -> bool {
    (0..=999).contains(&position.row) && (0..=999).contains(&position.column)
}

fn size_is_valid(size: Size) -> bool {
    (1..=1000).contains(&size.rows) && (1..=1000).contains(&size.columns)
}

fn widget_summary(scope: &Scope, dashboard_id: &str, record: &WidgetRecord) -> WidgetSummary {
    WidgetSummary {
        scope: scope.clone(),
        dashboard_id: dashboard_id.to_ascii_lowercase(),
        widget_id: record.id.to_ascii_lowercase(),
        name: record.name.clone(),
        contribution_id: record.contribution_id.clone(),
        position: record.position.map(Position::from),
        size: record.size.map(Size::from),
        revision: record.revision.clone(),
    }
}

/// The delete token, or `None` when the snapshot is incomplete.
fn delete_revision_token(
    collection_base: &str,
    scope: &Scope,
    dashboard_id: &str,
    dashboard: &DashboardRecord,
    widgets: &[WidgetRecord],
) -> Option<String> {
    let dashboard_etag = dashboard.revision.clone()?;
    let mut pairs = Vec::with_capacity(widgets.len());
    for widget in widgets {
        // Most widgets on Server 2020 report no revision of their own, while a
        // change to any widget bumps the dashboard revision (observed on Server
        // 2020). The layout revision therefore stands in for a missing per-widget
        // one, and the token still moves whenever the collection changes.
        let revision = widget
            .revision
            .clone()
            .filter(|etag| !etag.is_empty())
            .unwrap_or_else(|| dashboard_etag.clone());
        pairs.push((widget.id.to_ascii_lowercase(), revision));
    }
    Some(delete_revision_v1(
        collection_base,
        scope,
        dashboard_id,
        &dashboard_etag,
        &pairs,
    ))
}

/// Trim and bound a caller-supplied text field.
pub(crate) fn validated_text(
    value: &str,
    field: &str,
    max_chars: usize,
) -> Result<String, DashboardError> {
    let trimmed = value.trim();
    let length = value.chars().count();
    if trimmed.is_empty() || length > max_chars {
        return Err(DashboardError::invalid_input(
            field,
            format!("must be between 1 and {max_chars} characters"),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(DashboardError::invalid_input(
            field,
            "must not contain control characters",
        ));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::fake::{FakeDashboardClient, WriteAnswer};
    use super::*;
    use azure_devops_client::dashboard::{
        DashboardScope, Explicit, GridPosition, ProjectRecord, SettingsFormatVersion, TeamRecord,
        WidgetCatalogEntry, WidgetSize,
    };

    #[derive(Clone)]
    struct CapturingWriter(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for CapturingWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .expect("captured log")
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CapturingWriter {
        type Writer = Self;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
    const PROJECT_NAME: &str = "Delivery";
    const TEAM: &str = "10000000-0000-4000-8000-000000000004";
    const DASHBOARD: &str = "10000000-0000-4000-8000-000000000002";
    const TEAM_DASHBOARD: &str = "10000000-0000-4000-8000-000000000007";
    const WIDGET: &str = "10000000-0000-4000-8000-000000000003";

    #[test]
    fn dashboard_operation_telemetry_logs_outcomes_and_cancellation() {
        let output = Arc::new(std::sync::Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .with_writer(CapturingWriter(output.clone()))
            .finish();
        // A global dispatcher avoids intermittent loss of events when the
        // test harness runs other tracing callsites on parallel test threads.
        tracing::subscriber::set_global_default(subscriber)
            .expect("the test binary sets its global dispatcher only once");
        let cancelled_fake = Arc::new(FakeDashboardClient::new());
        let cancelled_operations = operations(&cancelled_fake);
        drop(OperationTrace::new(
            &cancelled_operations,
            "cancelled_operation",
        ));

        let fake = Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        let result = runtime.block_on(async {
            operations(&fake)
                .list_teams(ListTeamsParams {
                    project: PROJECT_NAME.into(),
                    ..Default::default()
                })
                .await
        });

        assert!(result.is_ok());
        let output = String::from_utf8(output.lock().unwrap().clone()).expect("utf-8 log");
        assert!(
            output.contains("operation=\"cancelled_operation\""),
            "captured logs did not contain the cancellation event: {output:?}"
        );
        assert!(output.contains("classification=\"cancelled\""));
        for expected in [
            "operation=\"list_teams\"",
            "api_profile=\"7.1-preview.3\"",
            "request_count=2",
            "duration_ms=",
            "classification=\"success\"",
        ] {
            assert!(
                output.contains(expected),
                "missing {expected} in {output:?}"
            );
        }
    }

    #[tokio::test]
    async fn unknown_scope_blocks_project_mutation() {
        let client = Arc::new(FakeDashboardClient::default());
        let operations = DashboardOperations::new(client);
        let mut wire = wire_dashboard(DASHBOARD, "Board", None, Some(vec![]));
        wire.scope_kind = Some(DashboardScopeKind::Unknown("future_scope".into()));
        wire.team_id = None;
        let error = operations
            .confirm_dashboard_scope(
                &Scope::project(PROJECT),
                &wire,
                operations.client().expect("client").deadline(),
            )
            .await
            .expect_err("unknown scope must block writes");
        assert_eq!(error.reason, DashboardReason::ScopeUnverified);
    }

    #[tokio::test]
    async fn directory_must_not_override_a_conflicting_observed_group() {
        let client = Arc::new(FakeDashboardClient::default());
        client.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Board",
            None,
            Some(vec![]),
        ));
        let operations = DashboardOperations::new(client);
        let mut wire = wire_dashboard(DASHBOARD, "Board", Some(TEAM), Some(vec![]));
        wire.scope_kind = None;
        let error = operations
            .confirm_dashboard_scope(
                &Scope::project(PROJECT),
                &wire,
                operations.client().expect("client").deadline(),
            )
            .await
            .expect_err("a real group contradicts project scope even without dashboardScope");
        assert_eq!(error.reason, DashboardReason::ScopeUnverified);
    }

    #[tokio::test]
    async fn dashboard_list_rejects_unrecognized_scope_instead_of_reporting_project() {
        let fake = Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        let mut dashboard = wire_dashboard(DASHBOARD, "Board", None, None);
        dashboard.scope_kind = Some(DashboardScopeKind::Unknown("future_scope".into()));
        dashboard.team_id = None;
        fake.dashboards.lock().unwrap().push(dashboard);

        let error = operations(&fake)
            .list_dashboards(ListDashboardsParams {
                project: PROJECT_NAME.into(),
                ..Default::default()
            })
            .await
            .expect_err("an unknown scope cannot be represented as project scope");

        assert_eq!(error.reason, DashboardReason::ScopeUnverified);
    }

    #[test]
    fn incomplete_widget_footprint_blocks_layout_validation() {
        let widget = wire_widget(WIDGET, "Unplaced", None, Some("3"));
        let conflict = rect_conflicts(
            &[widget],
            Position { row: 0, column: 0 },
            Size {
                rows: 1,
                columns: 1,
            },
            None,
        );
        assert_eq!(
            conflict
                .expect_err("unknown footprint is not free space")
                .reason,
            DashboardReason::LayoutConflict
        );
    }

    #[test]
    fn negative_observed_coordinates_block_layout_validation() {
        let widget = wire_widget(WIDGET, "Malformed", Some((-1, 0)), Some("3"));
        let error = rect_conflicts(
            &[widget],
            Position { row: 0, column: 0 },
            Size {
                rows: 1,
                columns: 1,
            },
            None,
        )
        .expect_err("negative observed coordinates are not usable layout data");
        assert_eq!(error.reason, DashboardReason::LayoutConflict);
    }

    fn wire_project() -> ProjectRecord {
        ProjectRecord {
            id: PROJECT.into(),
            name: PROJECT_NAME.into(),
        }
    }

    fn wire_dashboard(
        id: &str,
        name: &str,
        team: Option<&str>,
        widgets: Option<Vec<WidgetRecord>>,
    ) -> DashboardRecord {
        DashboardRecord {
            id: id.into(),
            name: name.into(),
            description: Some(String::new()),
            revision: Some("7".into()),
            web_url: None,
            scope_kind: Some(match team {
                Some(_) => DashboardScopeKind::Team,
                None => DashboardScopeKind::Project,
            }),
            refresh: Some(RefreshInterval::Disabled),
            position: Some(0),
            owner_id: Some("10000000-0000-4000-8000-000000000009".into()),
            team_id: Some(match team {
                Some(team) => team.into(),
                None => "00000000-0000-0000-0000-000000000000".into(),
            }),
            widgets,
        }
    }

    fn wire_widget(
        id: &str,
        name: &str,
        position: Option<(i32, i32)>,
        etag: Option<&str>,
    ) -> WidgetRecord {
        WidgetRecord {
            id: id.into(),
            name: name.into(),
            revision: etag.map(str::to_string),
            contribution_id: Some(
                "ms.vss-dashboards-web.Microsoft.VisualStudioOnline.Dashboards.QueryScalarWidget"
                    .into(),
            ),
            position: position.map(|(row, column)| GridPosition { row, column }),
            size: Some(WidgetSize {
                rows: 1,
                columns: 1,
            }),
            settings: Explicit::Absent,
            settings_version: Some(SettingsFormatVersion {
                major: 1,
                minor: 0,
                patch: 0,
            }),
        }
    }

    fn operations(fake: &std::sync::Arc<FakeDashboardClient>) -> DashboardOperations {
        DashboardOperations::new(fake.clone())
    }

    fn write_calls(fake: &FakeDashboardClient) -> usize {
        [
            "create_dashboard",
            "replace_dashboard_metadata",
            "create_widget",
            "patch_widget",
            "delete_dashboard",
            "delete_widget",
        ]
        .into_iter()
        .map(|name| fake.count(name))
        .sum()
    }

    /// A dashboard read in the wrong scope is refused before any write, and the
    /// refusal names the reason instead of the object.
    #[tokio::test]
    async fn dashboard_scope_mismatch_blocks_mutation() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![]),
        ));

        let ops = operations(&fake);
        let error = ops
            .get_dashboard(GetDashboardParams {
                scope: Scope::team(PROJECT, TEAM),
                dashboard_id: DASHBOARD.into(),
                offset: None,
                limit: None,
            })
            .await
            .expect_err("a project dashboard read as a team dashboard must fail");

        assert_eq!(error.reason, DashboardReason::ScopeUnverified);
        assert_eq!(
            write_calls(&fake),
            0,
            "a scope mismatch must not dispatch any write"
        );
        assert_eq!(fake.count("get_dashboard"), 1);
    }

    /// Two dashboards may share a name; the scope plus ID is what distinguishes
    /// them, and both are reported.
    #[tokio::test]
    async fn list_returns_duplicate_names_with_distinct_scopes() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards.lock().unwrap().extend([
            wire_dashboard(DASHBOARD, "Release sync", None, None),
            wire_dashboard(TEAM_DASHBOARD, "Release sync", Some(TEAM), None),
        ]);

        let ops = operations(&fake);
        let result = ops
            .list_dashboards(ListDashboardsParams {
                project: PROJECT_NAME.into(),
                ..Default::default()
            })
            .await
            .expect("list");

        assert_eq!(result.dashboards.items.len(), 2);
        assert_eq!(result.dashboards.total, Some(2));
        let scopes: Vec<&str> = result
            .dashboards
            .items
            .iter()
            .map(|item| item.scope.kind_str())
            .collect();
        assert_eq!(scopes, vec!["project", "team"]);
        let ids: Vec<&str> = result
            .dashboards
            .items
            .iter()
            .map(|item| item.dashboard_id.as_str())
            .collect();
        assert!(ids.contains(&DASHBOARD));
        assert!(ids.contains(&TEAM_DASHBOARD));
        assert_eq!(
            result.dashboards.items[1].scope.team_id(),
            Some(TEAM),
            "the team dashboard keeps its team"
        );
    }

    /// Filtering and ordering happen before paging, so a page is stable for one
    /// read and `total` describes the filtered list.
    #[tokio::test]
    async fn list_filter_paginates_after_sort() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards.lock().unwrap().extend([
            wire_dashboard("10000000-0000-4000-8000-00000000000a", "Zeta", None, None),
            wire_dashboard(
                "10000000-0000-4000-8000-00000000000b",
                "alphabet",
                None,
                None,
            ),
            wire_dashboard("10000000-0000-4000-8000-00000000000c", "Beta", None, None),
            wire_dashboard("10000000-0000-4000-8000-00000000000d", "alpha", None, None),
        ]);

        let ops = operations(&fake);
        let first = ops
            .list_dashboards(ListDashboardsParams {
                project: PROJECT_NAME.into(),
                name_contains: Some("ALPHA".into()),
                limit: Some(1),
                ..Default::default()
            })
            .await
            .expect("first page");
        assert_eq!(
            first.dashboards.items.len(),
            1,
            "only one item fits the page"
        );
        assert_eq!(first.dashboards.items[0].name, "alpha");
        assert_eq!(first.dashboards.next_offset, Some(1));
        assert_eq!(first.dashboards.total, Some(2));

        let second = ops
            .list_dashboards(ListDashboardsParams {
                project: PROJECT_NAME.into(),
                name_contains: Some("alpha".into()),
                offset: Some(1),
                limit: Some(1),
                ..Default::default()
            })
            .await
            .expect("second page");
        assert_eq!(second.dashboards.items[0].name, "alphabet");
        assert_eq!(second.dashboards.next_offset, None);
        assert_eq!(second.dashboards.total, Some(2));
    }

    #[tokio::test]
    async fn discovery_rejects_ids_that_cannot_address_an_object() {
        let fake = Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.teams.lock().unwrap().push(TeamRecord {
            id: "00000000-0000-0000-0000-000000000000".into(),
            name: "Team with no identity".into(),
            description: None,
        });
        fake.dashboards
            .lock()
            .unwrap()
            .push(wire_dashboard("not-a-guid", "Board", None, None));
        fake.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Board with invalid layout",
            None,
            Some(vec![wire_widget("not-a-guid", "Widget", None, Some("3"))]),
        ));

        let ops = operations(&fake);
        let teams = ops
            .list_teams(ListTeamsParams {
                project: PROJECT_NAME.into(),
                ..Default::default()
            })
            .await
            .expect_err("the published team ID must be usable");
        let dashboards = ops
            .list_dashboards(ListDashboardsParams {
                project: PROJECT_NAME.into(),
                ..Default::default()
            })
            .await
            .expect_err("the published dashboard ID must be usable");
        let layout = ops
            .get_dashboard(GetDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                offset: None,
                limit: None,
            })
            .await
            .expect_err("the published widget ID must be usable");
        for error in [teams, dashboards, layout] {
            assert_eq!(error.reason, DashboardReason::UpstreamRejected);
        }
    }

    /// Core teams are paged upstream as `limit + 1`, so the continuation is
    /// known without claiming a total we were never told.
    #[tokio::test]
    async fn list_teams_never_guesses_total() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.teams.lock().unwrap().extend([
            TeamRecord {
                id: TEAM.into(),
                name: "Delivery".into(),
                description: None,
            },
            TeamRecord {
                id: "10000000-0000-4000-8000-00000000000a".into(),
                name: "Platform".into(),
                description: None,
            },
            TeamRecord {
                id: "10000000-0000-4000-8000-00000000000b".into(),
                name: "Quality".into(),
                description: None,
            },
        ]);

        let ops = operations(&fake);
        let first = ops
            .list_teams(ListTeamsParams {
                project: PROJECT_NAME.into(),
                offset: None,
                limit: Some(2),
            })
            .await
            .expect("first page");
        assert_eq!(first.teams.items.len(), 2);
        assert_eq!(first.teams.next_offset, Some(2));
        assert_eq!(first.teams.total, None, "the total is not known");
        assert_eq!(
            *fake.last_team_page.lock().unwrap(),
            Some((3, 0)),
            "one extra row is read to learn whether a next page exists"
        );

        let last = ops
            .list_teams(ListTeamsParams {
                project: PROJECT_NAME.into(),
                offset: Some(2),
                limit: Some(2),
            })
            .await
            .expect("last page");
        assert_eq!(last.teams.items.len(), 1);
        assert_eq!(last.teams.next_offset, None);
        assert_eq!(last.teams.total, None);
    }

    /// The widget collection is read separately only when the dashboard does
    /// not carry it; reading it always would double the cost of every get.
    #[tokio::test]
    async fn get_dashboard_uses_widget_collection_only_when_needed() {
        let embedded = std::sync::Arc::new(FakeDashboardClient::new());
        embedded.projects.lock().unwrap().push(wire_project());
        embedded.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![wire_widget(
                WIDGET,
                "Key requirements",
                Some((0, 0)),
                Some("3"),
            )]),
        ));

        let ops = operations(&embedded);
        let result = ops
            .get_dashboard(GetDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                offset: None,
                limit: None,
            })
            .await
            .expect("embedded collection");
        assert_eq!(result.widgets.items.len(), 1);
        assert_eq!(result.dashboard.widget_count, Some(1));
        assert_eq!(embedded.count("get_widgets"), 0);

        let separate = std::sync::Arc::new(FakeDashboardClient::new());
        separate.projects.lock().unwrap().push(wire_project());
        separate.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            None,
        ));
        separate.widgets.lock().unwrap().push((
            DASHBOARD.into(),
            vec![
                wire_widget(WIDGET, "Key requirements", Some((1, 0)), Some("3")),
                wire_widget(
                    "10000000-0000-4000-8000-000000000008",
                    "Positionless",
                    None,
                    Some("2"),
                ),
            ],
        ));

        let ops = operations(&separate);
        let result = ops
            .get_dashboard(GetDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                offset: None,
                limit: None,
            })
            .await
            .expect("separate collection");
        assert_eq!(separate.count("get_widgets"), 1);
        assert_eq!(result.widgets.items.len(), 2);
        assert_eq!(
            result.widgets.items[0].widget_id, WIDGET,
            "widgets are ordered by position"
        );
        assert_eq!(
            result.widgets.items[1].widget_id, "10000000-0000-4000-8000-000000000008",
            "positionless widgets come last"
        );
    }

    #[tokio::test]
    async fn get_dashboard_rejects_widget_layout_outside_result_schema() {
        let fake = Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        let mut malformed = wire_widget(WIDGET, "Key requirements", Some((1000, 0)), Some("3"));
        malformed.size = Some(WidgetSize {
            rows: 1,
            columns: 1,
        });
        fake.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![malformed]),
        ));

        let error = operations(&fake)
            .get_dashboard(GetDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                offset: None,
                limit: None,
            })
            .await
            .expect_err("invalid upstream geometry must not escape the result schema");

        assert_eq!(error.reason, DashboardReason::UpstreamRejected);
        assert_eq!(fake.count("get_widgets"), 0);
    }

    /// Settings stay three distinct states: absent, an explicit null and a
    /// payload. They are only returned when the caller asked for them.
    #[tokio::test]
    async fn get_widget_preserves_explicit_null_only_on_request() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards
            .lock()
            .unwrap()
            .push(wire_dashboard(DASHBOARD, "Release sync", None, None));
        let mut null_widget = wire_widget(WIDGET, "Team notes", Some((2, 2)), Some("2"));
        null_widget.settings = Explicit::Null;
        fake.widgets
            .lock()
            .unwrap()
            .push((DASHBOARD.into(), vec![null_widget]));

        let ops = operations(&fake);
        let without = ops
            .get_dashboard_widget(GetDashboardWidgetParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                widget_id: WIDGET.into(),
                include_settings: None,
            })
            .await
            .expect("widget without settings");
        assert_eq!(without.widget.settings, None);
        assert_eq!(without.widget.revision.as_deref(), Some("2"));

        let with = ops
            .get_dashboard_widget(GetDashboardWidgetParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                widget_id: WIDGET.into(),
                include_settings: Some(true),
            })
            .await
            .expect("widget with settings");
        assert_eq!(
            with.widget.settings,
            Some(None),
            "null is not an empty payload"
        );
        assert_eq!(
            with.widget.settings_version,
            Some(SettingsVersion {
                major: 1,
                minor: 0,
                patch: 0
            })
        );
    }

    #[tokio::test]
    async fn get_widget_rejects_settings_version_outside_result_schema() {
        let fake = Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards
            .lock()
            .unwrap()
            .push(wire_dashboard(DASHBOARD, "Release sync", None, None));
        let mut malformed = wire_widget(WIDGET, "Key requirements", Some((0, 0)), Some("3"));
        malformed.settings_version = Some(SettingsFormatVersion {
            major: 2_147_483_648,
            minor: 0,
            patch: 0,
        });
        fake.widgets
            .lock()
            .unwrap()
            .push((DASHBOARD.into(), vec![malformed]));

        let error = operations(&fake)
            .get_dashboard_widget(GetDashboardWidgetParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                widget_id: WIDGET.into(),
                include_settings: Some(true),
            })
            .await
            .expect_err("invalid settings version must not escape the result schema");

        assert_eq!(error.reason, DashboardReason::UpstreamRejected);
    }

    /// A catalog entry without a global contribution ID cannot be written, so it
    /// is published as read-only instead of failing later at POST time.
    #[tokio::test]
    async fn catalog_keeps_unresolved_entries_read_only() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.widget_types.lock().unwrap().extend([
            WidgetCatalogEntry {
                contribution_id: Some("ms.vss-dashboards-web.QueryTile".into()),
                name: "Query Tile".into(),
                description: Some("Summary of a shared query".into()),
                visible: Some(true),
                enabled: Some(true),
                allowed_sizes: vec![WidgetSize {
                    rows: 1,
                    columns: 1,
                }],
            },
            WidgetCatalogEntry {
                contribution_id: None,
                name: "Query Tile".into(),
                description: None,
                visible: Some(true),
                enabled: Some(true),
                allowed_sizes: vec![],
            },
            WidgetCatalogEntry {
                contribution_id: Some("ms.vss-dashboards-web.Markdown".into()),
                name: "Markdown".into(),
                description: None,
                visible: Some(false),
                enabled: Some(false),
                allowed_sizes: vec![],
            },
        ]);

        let ops = operations(&fake);
        let visible = ops
            .list_dashboard_widget_types(ListDashboardWidgetTypesParams {
                project_id: PROJECT.into(),
                ..Default::default()
            })
            .await
            .expect("visible catalog");
        assert_eq!(
            visible.widget_types.items.len(),
            2,
            "hidden and disabled entries are not offered by default"
        );
        assert_eq!(visible.widget_types.total, Some(2));
        assert_eq!(
            visible.widget_types.items[0].contribution_id.as_deref(),
            Some("ms.vss-dashboards-web.QueryTile"),
            "the writable entry wins a name tie"
        );
        assert_eq!(
            visible.widget_types.items[0].configuration_modes,
            vec![ConfigurationMode::Default, ConfigurationMode::Opaque]
        );
        assert_eq!(visible.widget_types.items[1].contribution_id, None);
        assert!(
            visible.widget_types.items[1].configuration_modes.is_empty(),
            "an unresolved entry is read-only"
        );

        let all = ops
            .list_dashboard_widget_types(ListDashboardWidgetTypesParams {
                project_id: PROJECT.into(),
                include_unavailable: Some(true),
                ..Default::default()
            })
            .await
            .expect("full catalog");
        assert_eq!(all.widget_types.items.len(), 3);
    }

    #[tokio::test]
    async fn catalog_rejects_allowed_sizes_outside_result_schema() {
        let fake = Arc::new(FakeDashboardClient::new());
        let mut malformed = catalog_entry(vec![(1, 1)], true, true);
        malformed.allowed_sizes = vec![WidgetSize {
            rows: 0,
            columns: 1,
        }];
        fake.widget_types.lock().unwrap().push(malformed);

        let error = operations(&fake)
            .list_dashboard_widget_types(ListDashboardWidgetTypesParams {
                project_id: PROJECT.into(),
                search: None,
                include_unavailable: None,
                offset: None,
                limit: None,
            })
            .await
            .expect_err("invalid catalog geometry must not escape the result schema");

        assert_eq!(error.reason, DashboardReason::UpstreamRejected);
    }

    /// The delete token exists only when every part of the snapshot is known.
    #[tokio::test]
    async fn delete_revision_is_emitted_only_for_a_complete_snapshot() {
        let complete = std::sync::Arc::new(FakeDashboardClient::new());
        complete.projects.lock().unwrap().push(wire_project());
        complete.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![wire_widget(
                WIDGET,
                "Key requirements",
                Some((0, 0)),
                Some("3"),
            )]),
        ));

        let ops = operations(&complete);
        let result = ops
            .get_dashboard(GetDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                offset: None,
                limit: None,
            })
            .await
            .expect("dashboard");
        let expected = delete_revision_v1(
            complete.base.as_str(),
            &Scope::project(PROJECT),
            DASHBOARD,
            "7",
            &[(WIDGET.to_string(), "3".to_string())],
        );
        assert_eq!(
            result.dashboard.delete_revision.as_deref(),
            Some(expected.as_str())
        );

        let unrevisioned = std::sync::Arc::new(FakeDashboardClient::new());
        unrevisioned.projects.lock().unwrap().push(wire_project());
        let mut without_revision = wire_dashboard(DASHBOARD, "Release sync", None, Some(vec![]));
        without_revision.revision = None;
        unrevisioned
            .dashboards
            .lock()
            .unwrap()
            .push(without_revision);
        let ops = operations(&unrevisioned);
        let result = ops
            .get_dashboard(GetDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                offset: None,
                limit: None,
            })
            .await
            .expect("dashboard");
        assert_eq!(
            result.dashboard.delete_revision, None,
            "a dashboard without a revision of its own cannot condition a delete"
        );
    }

    /// A caller error is reported before any request is dispatched.
    #[tokio::test]
    async fn invalid_paging_makes_no_request() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        let ops = operations(&fake);
        let error = ops
            .list_teams(ListTeamsParams {
                project: PROJECT_NAME.into(),
                offset: None,
                limit: Some(0),
            })
            .await
            .expect_err("limit 0");
        assert_eq!(error.reason, DashboardReason::InvalidInput);
        assert!(fake.calls().is_empty());
    }

    // -- mutation tests ------------------------------------------------------

    fn many_widgets(count: usize) -> Vec<WidgetRecord> {
        (0..count)
            .map(|index| {
                wire_widget(
                    &format!("10000000-0000-4000-8000-{index:012x}"),
                    &format!("Widget {index}"),
                    Some((index as i32, 0)),
                    Some("3"),
                )
            })
            .collect()
    }

    /// A team scope is verified with Core before the POST, so a mistyped team
    /// creates nothing.
    #[tokio::test]
    async fn dashboard_create_verifies_team_before_post() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.teams.lock().unwrap().push(TeamRecord {
            id: TEAM.into(),
            name: "Delivery".into(),
            description: None,
        });
        *fake.create_dashboard_answer.lock().unwrap() = Some(WriteAnswer::Applied(wire_dashboard(
            DASHBOARD,
            "Release sync",
            Some(TEAM),
            Some(vec![]),
        )));

        let ops = operations(&fake);
        let created = ops
            .create_dashboard(CreateDashboardParams {
                scope: Scope::team(PROJECT, TEAM),
                name: "  Release sync  ".into(),
                description: Some("Key requirements".into()),
                refresh_enabled: None,
            })
            .await
            .expect("create");
        assert_eq!(fake.count("get_team"), 1);
        assert_eq!(fake.count("create_dashboard"), 1);
        let body = fake.last_create_dashboard.lock().unwrap().clone().unwrap();
        assert_eq!(
            *fake.last_create_dashboard_scope.lock().unwrap(),
            Some(DashboardScope::team(PROJECT, TEAM))
        );
        assert_eq!(body.name, "Release sync", "the name is trimmed");
        assert_eq!(body.refresh_interval_minutes, 0);
        assert_eq!(body.description.as_deref(), Some("Key requirements"));
        assert_eq!(created.dashboard.scope, Scope::team(PROJECT, TEAM));
        assert_eq!(created.dashboard.dashboard_id, DASHBOARD);

        let unknown_team = std::sync::Arc::new(FakeDashboardClient::new());
        unknown_team.projects.lock().unwrap().push(wire_project());
        *unknown_team.create_dashboard_answer.lock().unwrap() = Some(WriteAnswer::Applied(
            wire_dashboard(DASHBOARD, "Release sync", Some(TEAM), Some(vec![])),
        ));
        let ops = operations(&unknown_team);
        let error = ops
            .create_dashboard(CreateDashboardParams {
                scope: Scope::team(PROJECT, TEAM),
                name: "Release sync".into(),
                description: None,
                refresh_enabled: None,
            })
            .await
            .expect_err("an unverifiable team must block the create");
        assert_eq!(error.reason, DashboardReason::ScopeUnverified);
        assert_eq!(
            unknown_team.count("create_dashboard"),
            0,
            "nothing is dispatched when the team is not verified"
        );
    }

    #[tokio::test]
    async fn project_dashboard_create_rejects_a_team_group_in_the_response() {
        for scope_kind in [None, Some(DashboardScopeKind::Project)] {
            let fake = Arc::new(FakeDashboardClient::new());
            let mut response = wire_dashboard(DASHBOARD, "Release sync", None, Some(vec![]));
            response.scope_kind = scope_kind;
            response.team_id = Some(TEAM.into());
            *fake.create_dashboard_answer.lock().unwrap() = Some(WriteAnswer::Applied(response));

            let error = operations(&fake)
                .create_dashboard(CreateDashboardParams {
                    scope: Scope::project(PROJECT),
                    name: "Release sync".into(),
                    description: None,
                    refresh_enabled: None,
                })
                .await
                .expect_err("a project response cannot carry a real team group");

            assert_eq!(error.reason, DashboardReason::WriteResultUnavailable);
            assert_eq!(error.write_outcome, Some(DashboardWriteOutcome::Applied));
            assert_eq!(fake.count("create_dashboard"), 1);
        }
    }

    /// A stale revision is refused after the pre-flight read and before the PUT.
    #[tokio::test]
    async fn dashboard_update_checks_etag_after_preflight() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards
            .lock()
            .unwrap()
            .push(wire_dashboard(DASHBOARD, "Release sync", None, None));

        let ops = operations(&fake);
        let error = ops
            .update_dashboard(UpdateDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_revision: "3".into(),
                changes: DashboardChanges {
                    name: Some("Renamed".into()),
                    ..Default::default()
                },
            })
            .await
            .expect_err("a stale revision must fail");
        assert_eq!(error.reason, DashboardReason::RevisionConflict);
        assert_eq!(
            error.write_outcome,
            Some(DashboardWriteOutcome::NotApplied),
            "a rejected write says it was not applied"
        );
        assert_eq!(fake.count("get_dashboard"), 1);
        assert_eq!(fake.count("replace_dashboard_metadata"), 0);
    }

    #[tokio::test]
    async fn dashboard_update_reports_missing_revision_as_unavailable() {
        let fake = Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        let mut observed = wire_dashboard(DASHBOARD, "Release sync", None, None);
        observed.revision = None;
        fake.dashboards.lock().unwrap().push(observed);

        let error = operations(&fake)
            .update_dashboard(UpdateDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_revision: "7".into(),
                changes: DashboardChanges {
                    name: Some("Renamed".into()),
                    ..Default::default()
                },
            })
            .await
            .expect_err("an unavailable revision cannot establish a conflict");

        assert_eq!(error.reason, DashboardReason::RevisionUnavailable);
        assert_eq!(error.write_outcome, Some(DashboardWriteOutcome::NotApplied));
        assert_eq!(fake.count("replace_dashboard_metadata"), 0);
    }

    /// A metadata edit carries the observed metadata and never the widgets.
    #[tokio::test]
    async fn dashboard_metadata_update_preserves_widgets() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        let mut observed = wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![wire_widget(
                WIDGET,
                "Key requirements",
                Some((0, 0)),
                Some("3"),
            )]),
        );
        observed.description = Some("Key requirements for the release sync".into());
        observed.position = Some(1);
        observed.refresh = Some(RefreshInterval::EveryMinutes(5));
        fake.dashboards.lock().unwrap().push(observed.clone());
        *fake.replace_dashboard_answer.lock().unwrap() = Some(WriteAnswer::Applied(
            wire_dashboard(DASHBOARD, "Release sync 2027", None, Some(vec![])),
        ));

        let ops = operations(&fake);
        let updated = ops
            .update_dashboard(UpdateDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_revision: "7".into(),
                changes: DashboardChanges {
                    name: Some("Release sync 2027".into()),
                    ..Default::default()
                },
            })
            .await
            .expect("update");
        assert!(updated.changed);

        let body = fake.last_replace_dashboard.lock().unwrap().clone().unwrap();
        assert_eq!(body.name, "Release sync 2027");
        assert_eq!(
            body.description.as_deref(),
            Some("Key requirements for the release sync"),
            "an untouched description is preserved"
        );
        assert_eq!(
            body.position,
            Some(1),
            "the dashboard position is preserved"
        );
        assert_eq!(
            body.owner_id.as_deref(),
            Some("10000000-0000-4000-8000-000000000009")
        );
        assert_eq!(body.scope_kind, Some(DashboardScopeKind::Project));
        assert_eq!(body.expected_revision.as_deref(), Some("7"));
    }

    #[tokio::test]
    async fn dashboard_update_rejects_a_mismatched_response_id_after_apply() {
        let fake = Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards
            .lock()
            .unwrap()
            .push(wire_dashboard(DASHBOARD, "Release sync", None, None));
        *fake.replace_dashboard_answer.lock().unwrap() = Some(WriteAnswer::Applied(
            wire_dashboard(TEAM_DASHBOARD, "Renamed", None, None),
        ));

        let error = operations(&fake)
            .update_dashboard(UpdateDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_revision: "7".into(),
                changes: DashboardChanges {
                    name: Some("Renamed".into()),
                    ..Default::default()
                },
            })
            .await
            .expect_err("a representation for another dashboard cannot be returned as success");

        assert_eq!(error.reason, DashboardReason::WriteResultUnavailable);
        assert_eq!(error.write_outcome, Some(DashboardWriteOutcome::Applied));
        assert_eq!(fake.count("replace_dashboard_metadata"), 1);
    }

    /// An update that names no field cannot be interpreted as "change nothing".
    #[tokio::test]
    async fn dashboard_empty_patch_is_invalid() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        let ops = operations(&fake);
        let error = ops
            .update_dashboard(UpdateDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_revision: "7".into(),
                changes: DashboardChanges::default(),
            })
            .await
            .expect_err("empty changes");
        assert_eq!(error.reason, DashboardReason::InvalidInput);
        assert!(fake.calls().is_empty());
    }

    /// A no-op update reports `changed: false` and dispatches nothing.
    #[tokio::test]
    async fn dashboard_noop_skips_put() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards
            .lock()
            .unwrap()
            .push(wire_dashboard(DASHBOARD, "Release sync", None, None));

        let ops = operations(&fake);
        let result = ops
            .update_dashboard(UpdateDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_revision: "7".into(),
                changes: DashboardChanges {
                    name: Some("Release sync".into()),
                    refresh_enabled: Some(false),
                    ..Default::default()
                },
            })
            .await
            .expect("no-op");
        assert!(!result.changed);
        assert_eq!(fake.count("replace_dashboard_metadata"), 0);
        assert_eq!(result.dashboard.name, "Release sync");
    }

    #[tokio::test]
    async fn dashboard_noop_does_not_require_a_refresh_interval() {
        let fake = Arc::new(FakeDashboardClient::new());
        let mut observed = wire_dashboard(DASHBOARD, "Release sync", None, None);
        observed.refresh = None;
        fake.dashboards.lock().unwrap().push(observed);

        let result = operations(&fake)
            .update_dashboard(UpdateDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_revision: "7".into(),
                changes: DashboardChanges {
                    name: Some("Release sync".into()),
                    ..Default::default()
                },
            })
            .await
            .expect("no-op does not need metadata for a PUT");
        assert!(!result.changed);
        assert_eq!(fake.count("replace_dashboard_metadata"), 0);
    }

    #[tokio::test]
    async fn explicitly_disabling_unreported_refresh_writes_the_requested_value() {
        let fake = Arc::new(FakeDashboardClient::new());
        let mut observed = wire_dashboard(DASHBOARD, "Release sync", None, None);
        observed.refresh = None;
        fake.dashboards.lock().unwrap().push(observed);
        *fake.replace_dashboard_answer.lock().unwrap() = Some(WriteAnswer::Applied(
            wire_dashboard(DASHBOARD, "Release sync", None, None),
        ));

        let result = operations(&fake)
            .update_dashboard(UpdateDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_revision: "7".into(),
                changes: DashboardChanges {
                    refresh_enabled: Some(false),
                    ..Default::default()
                },
            })
            .await
            .expect("an explicit setting can replace an unreported interval");
        assert!(result.changed);
        assert_eq!(result.dashboard.refresh_enabled, Some(false));
        assert_eq!(fake.count("replace_dashboard_metadata"), 1);
        assert_eq!(
            fake.last_replace_dashboard
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .refresh_interval_minutes,
            Some(0)
        );
    }

    #[tokio::test]
    async fn dashboard_rename_refuses_to_guess_an_unreported_refresh_interval() {
        let fake = Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        let mut observed = wire_dashboard(DASHBOARD, "Release sync", None, None);
        observed.refresh = None;
        fake.dashboards.lock().unwrap().push(observed);
        *fake.replace_dashboard_answer.lock().unwrap() = Some(WriteAnswer::Applied(
            wire_dashboard(DASHBOARD, "Renamed", None, None),
        ));

        let error = operations(&fake)
            .update_dashboard(UpdateDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_revision: "7".into(),
                changes: DashboardChanges {
                    name: Some("Renamed".into()),
                    ..Default::default()
                },
            })
            .await
            .expect_err("rename must not turn an unknown interval into refresh off");

        assert_eq!(
            error.reason,
            DashboardReason::UnsupportedOperation,
            "{error:?}"
        );
        assert_eq!(fake.count("replace_dashboard_metadata"), 0);
    }

    /// The delete token covers every widget, including those outside the page
    /// the caller read.
    #[tokio::test]
    async fn dashboard_delete_snapshot_includes_all_widgets() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        let widgets = many_widgets(30);
        fake.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(widgets.clone()),
        ));

        let ops = operations(&fake);
        let page = ops
            .get_dashboard(GetDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                offset: None,
                limit: Some(1),
            })
            .await
            .expect("first page");
        assert_eq!(page.widgets.items.len(), 1);
        assert_eq!(page.dashboard.widget_count, Some(30));

        let pairs: Vec<(String, String)> = widgets
            .iter()
            .map(|widget| (widget.id.clone(), "3".to_string()))
            .collect();
        let expected = delete_revision_v1(
            fake.base.as_str(),
            &Scope::project(PROJECT),
            DASHBOARD,
            "7",
            &pairs,
        );
        assert_eq!(
            page.dashboard.delete_revision.as_deref(),
            Some(expected.as_str()),
            "the token covers all 30 widgets, not just the visible page"
        );

        let deleted = ops
            .delete_dashboard(DeleteDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_delete_revision: expected,
                confirm_name: "Release sync".into(),
            })
            .await
            .expect("delete");
        assert_eq!(deleted.observed_widget_count, 30);
        assert!(deleted.deleted);
        assert_eq!(fake.count("delete_dashboard"), 1);
    }

    /// The confirmation name is compared literally: it identifies the target, so
    /// a different spelling is a different request.
    #[tokio::test]
    async fn dashboard_delete_requires_exact_name() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![]),
        ));

        let ops = operations(&fake);
        let token = delete_revision_v1(
            fake.base.as_str(),
            &Scope::project(PROJECT),
            DASHBOARD,
            "7",
            &[],
        );
        let error = ops
            .delete_dashboard(DeleteDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_delete_revision: token,
                confirm_name: "release sync".into(),
            })
            .await
            .expect_err("a different name must not delete");
        assert_eq!(error.reason, DashboardReason::ConfirmationRequired);
        assert_eq!(fake.count("delete_dashboard"), 0);
    }

    /// An incomplete snapshot cannot condition a delete.
    #[tokio::test]
    async fn dashboard_delete_rejects_missing_revision() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        let mut dashboard = wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![wire_widget(
                WIDGET,
                "Key requirements",
                Some((0, 0)),
                Some("3"),
            )]),
        );
        dashboard.revision = None;
        fake.dashboards.lock().unwrap().push(dashboard);

        let ops = operations(&fake);
        let error = ops
            .delete_dashboard(DeleteDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_delete_revision: "v1:whatever".into(),
                confirm_name: "Release sync".into(),
            })
            .await
            .expect_err("a dashboard without a revision blocks the delete");
        assert_eq!(error.reason, DashboardReason::RevisionUnavailable);
        assert_eq!(fake.count("delete_dashboard"), 0);
    }

    /// A stale token blocks the delete even when the name matches.
    #[tokio::test]
    async fn dashboard_delete_rejects_a_stale_snapshot() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![wire_widget(
                WIDGET,
                "Key requirements",
                Some((0, 0)),
                Some("3"),
            )]),
        ));

        let ops = operations(&fake);
        let error = ops
            .delete_dashboard(DeleteDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_delete_revision: "v1:stale".into(),
                confirm_name: "Release sync".into(),
            })
            .await
            .expect_err("a stale snapshot must not delete");
        assert_eq!(error.reason, DashboardReason::RevisionConflict);
        assert_eq!(fake.count("delete_dashboard"), 0);
    }

    /// A write Azure DevOps applies without describing is reported as applied,
    /// so the caller re-reads instead of writing twice.
    #[tokio::test]
    async fn dashboard_create_reports_applied_without_result() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        *fake.create_dashboard_answer.lock().unwrap() = Some(WriteAnswer::AppliedWithoutResult);

        let ops = operations(&fake);
        let error = ops
            .create_dashboard(CreateDashboardParams {
                scope: Scope::project(PROJECT),
                name: "Release sync".into(),
                description: None,
                refresh_enabled: None,
            })
            .await
            .expect_err("no representation");
        assert_eq!(error.reason, DashboardReason::WriteResultUnavailable);
        assert_eq!(error.write_outcome, Some(DashboardWriteOutcome::Applied));
        assert_eq!(fake.count("create_dashboard"), 1);
    }

    /// A rejection from Azure DevOps is a definitive answer: the write was not
    /// applied and the caller sees the upstream status.
    #[tokio::test]
    async fn dashboard_update_reports_upstream_rejection() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards
            .lock()
            .unwrap()
            .push(wire_dashboard(DASHBOARD, "Release sync", None, None));
        *fake.replace_dashboard_answer.lock().unwrap() = Some(WriteAnswer::Rejected(
            azure_devops_client::dashboard::DashboardClientError::with_status(
                azure_devops_client::dashboard::DashboardClientErrorKind::UpstreamRejected,
                400,
                "replace_dashboard_metadata: Azure DevOps answered HTTP 400",
            ),
        ));

        let ops = operations(&fake);
        let error = ops
            .update_dashboard(UpdateDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                expected_revision: "7".into(),
                changes: DashboardChanges {
                    description: Some("Updated".into()),
                    ..Default::default()
                },
            })
            .await
            .expect_err("400");
        assert_eq!(error.reason, DashboardReason::UpstreamRejected);
        assert_eq!(error.write_outcome, Some(DashboardWriteOutcome::NotApplied));
        assert_eq!(fake.count("replace_dashboard_metadata"), 1);
    }

    // -- widget mutation tests -----------------------------------------------

    const NEW_WIDGET: &str = "10000000-0000-4000-8000-00000000000f";
    const QUERY_TILE: &str =
        "ms.vss-dashboards-web.Microsoft.VisualStudioOnline.Dashboards.QueryScalarWidget";

    fn catalog_entry(sizes: Vec<(i32, i32)>, visible: bool, enabled: bool) -> WidgetCatalogEntry {
        WidgetCatalogEntry {
            contribution_id: Some(QUERY_TILE.into()),
            name: "Query Tile".into(),
            description: None,
            visible: Some(visible),
            enabled: Some(enabled),
            allowed_sizes: sizes
                .into_iter()
                .map(|(rows, columns)| WidgetSize { rows, columns })
                .collect(),
        }
    }

    /// A fixture with one 1x1 widget already at the origin.
    fn widget_fixture(fake: &FakeDashboardClient) {
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![wire_widget(
                WIDGET,
                "Key requirements",
                Some((0, 0)),
                Some("3"),
            )]),
        ));
        fake.widget_types
            .lock()
            .unwrap()
            .push(catalog_entry(vec![(1, 1), (2, 2)], true, true));
    }

    fn add_params(position: (i32, i32), size: (i32, i32)) -> AddDashboardWidgetParams {
        AddDashboardWidgetParams {
            scope: Scope::project(PROJECT),
            dashboard_id: DASHBOARD.into(),
            contribution_id: QUERY_TILE.into(),
            name: "Key requirements".into(),
            position: Position {
                row: position.0,
                column: position.1,
            },
            size: Size {
                rows: size.0,
                columns: size.1,
            },
            configuration: None,
        }
    }

    /// The catalog and the grid are both checked before the POST.
    #[tokio::test]
    async fn widget_add_checks_catalog_and_grid_before_post() {
        let occupied = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&occupied);
        *occupied.create_widget_answer.lock().unwrap() = Some(WriteAnswer::Applied(wire_widget(
            NEW_WIDGET,
            "Key requirements",
            Some((0, 0)),
            Some("1"),
        )));
        let ops = operations(&occupied);
        let error = ops
            .add_dashboard_widget(add_params((0, 0), (1, 1)))
            .await
            .expect_err("the cell is taken");
        assert_eq!(error.reason, DashboardReason::LayoutConflict);
        assert_eq!(occupied.count("create_widget"), 0);

        let unknown_type = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&unknown_type);
        let ops = operations(&unknown_type);
        let error = ops
            .add_dashboard_widget(AddDashboardWidgetParams {
                contribution_id: "ms.example.NotInCatalog".into(),
                position: Position { row: 1, column: 0 },
                ..add_params((1, 0), (1, 1))
            })
            .await
            .expect_err("the catalog decides the write key");
        assert_eq!(error.reason, DashboardReason::WidgetTypeUnavailable);
        assert_eq!(unknown_type.count("create_widget"), 0);

        let wrong_size = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&wrong_size);
        let ops = operations(&wrong_size);
        let error = ops
            .add_dashboard_widget(add_params((1, 0), (3, 1)))
            .await
            .expect_err("the catalog decides the allowed sizes");
        assert_eq!(error.reason, DashboardReason::WidgetTypeUnavailable);
        assert_eq!(wrong_size.count("create_widget"), 0);

        let accepted = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&accepted);
        *accepted.create_widget_answer.lock().unwrap() = Some(WriteAnswer::Applied(wire_widget(
            NEW_WIDGET,
            "Key requirements",
            Some((0, 1)),
            Some("1"),
        )));
        let ops = operations(&accepted);
        let added = ops
            .add_dashboard_widget(add_params((0, 1), (1, 1)))
            .await
            .expect("a free cell is added");
        assert_eq!(added.widget.widget_id, NEW_WIDGET);
        let body = accepted.last_create_widget.lock().unwrap().clone().unwrap();
        assert_eq!(body.contribution_id, QUERY_TILE);
        assert_eq!(body.position.row, 0);
        assert_eq!(body.position.column, 1);
        assert!(body.settings.is_none(), "the default mode has no settings");
    }

    #[tokio::test]
    async fn widget_add_rejects_an_invalid_response_id_after_apply() {
        let fake = Arc::new(FakeDashboardClient::new());
        widget_fixture(&fake);
        *fake.create_widget_answer.lock().unwrap() = Some(WriteAnswer::Applied(wire_widget(
            "not-a-guid",
            "Key requirements",
            Some((0, 1)),
            Some("1"),
        )));

        let error = operations(&fake)
            .add_dashboard_widget(add_params((0, 1), (1, 1)))
            .await
            .expect_err("a create response must identify the new widget");

        assert_eq!(error.reason, DashboardReason::WriteResultUnavailable);
        assert_eq!(error.write_outcome, Some(DashboardWriteOutcome::Applied));
        assert_eq!(fake.count("create_widget"), 1);
    }

    #[tokio::test]
    async fn widget_add_reports_invalid_applied_layout_as_unusable_result() {
        let fake = Arc::new(FakeDashboardClient::new());
        widget_fixture(&fake);
        let mut malformed = wire_widget(NEW_WIDGET, "Key requirements", Some((1000, 1)), Some("1"));
        malformed.size = Some(WidgetSize {
            rows: 1,
            columns: 1,
        });
        *fake.create_widget_answer.lock().unwrap() = Some(WriteAnswer::Applied(malformed));

        let error = operations(&fake)
            .add_dashboard_widget(add_params((0, 1), (1, 1)))
            .await
            .expect_err("an applied response outside the result schema is unusable");

        assert_eq!(error.reason, DashboardReason::WriteResultUnavailable);
        assert_eq!(error.write_outcome, Some(DashboardWriteOutcome::Applied));
    }

    #[tokio::test]
    async fn oversized_widget_settings_are_invalid_before_any_read() {
        let fake = Arc::new(FakeDashboardClient::new());
        widget_fixture(&fake);
        let error = operations(&fake)
            .add_dashboard_widget(AddDashboardWidgetParams {
                configuration: Some(AddWidgetConfiguration::Opaque {
                    settings: "é".repeat(32_769),
                    settings_version: None,
                }),
                ..add_params((1, 0), (1, 1))
            })
            .await
            .expect_err("settings larger than 65,536 UTF-8 bytes must be refused");

        assert_eq!(
            (error.reason, fake.calls()),
            (DashboardReason::InvalidInput, vec![])
        );
    }

    #[tokio::test]
    async fn widget_add_rejects_out_of_range_settings_version_before_write() {
        let fake = Arc::new(FakeDashboardClient::new());
        widget_fixture(&fake);
        *fake.create_widget_answer.lock().unwrap() = Some(WriteAnswer::Applied(wire_widget(
            NEW_WIDGET,
            "Key requirements",
            Some((0, 1)),
            Some("1"),
        )));

        let error = operations(&fake)
            .add_dashboard_widget(AddDashboardWidgetParams {
                configuration: Some(AddWidgetConfiguration::Opaque {
                    settings: "{}".into(),
                    settings_version: Some(SettingsVersion {
                        major: -1,
                        minor: 2_147_483_648,
                        patch: 0,
                    }),
                }),
                ..add_params((1, 0), (1, 1))
            })
            .await
            .expect_err("invalid settings version must not reach Azure DevOps");

        assert_eq!(error.reason, DashboardReason::InvalidInput);
        assert_eq!(fake.count("create_widget"), 0);
    }

    /// Touching edges are allowed, overlap is not.
    #[tokio::test]
    async fn widget_layout_disallows_overlap_but_accepts_touching_edges() {
        let touching = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&touching);
        *touching.create_widget_answer.lock().unwrap() = Some(WriteAnswer::Applied(wire_widget(
            NEW_WIDGET,
            "Key requirements",
            Some((1, 0)),
            Some("1"),
        )));
        let ops = operations(&touching);
        ops.add_dashboard_widget(add_params((1, 0), (1, 1)))
            .await
            .expect("a widget directly below touches the existing one");
        assert_eq!(touching.count("create_widget"), 1);

        let overlap = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&overlap);
        let ops = operations(&overlap);
        let error = ops
            .add_dashboard_widget(add_params((0, 0), (2, 2)))
            .await
            .expect_err("a 2x2 at the origin covers the existing widget");
        assert_eq!(error.reason, DashboardReason::LayoutConflict);
        assert_eq!(overlap.count("create_widget"), 0);
    }

    fn update_params(changes: WidgetChanges, expected: &str) -> UpdateDashboardWidgetParams {
        UpdateDashboardWidgetParams {
            scope: Scope::project(PROJECT),
            dashboard_id: DASHBOARD.into(),
            widget_id: WIDGET.into(),
            expected_revision: expected.into(),
            changes,
        }
    }

    /// Renaming a widget sends only the name, so the stored settings and the
    /// settings version are untouched.
    #[tokio::test]
    async fn widget_patch_preserves_unrelated_settings() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&fake);
        *fake.patch_widget_answer.lock().unwrap() = Some(WriteAnswer::Applied(wire_widget(
            WIDGET,
            "Key requirements 2027",
            Some((0, 0)),
            Some("4"),
        )));

        let ops = operations(&fake);
        let updated = ops
            .update_dashboard_widget(update_params(
                WidgetChanges {
                    name: Some("Key requirements 2027".into()),
                    ..Default::default()
                },
                "3",
            ))
            .await
            .expect("rename");
        assert!(updated.changed);
        assert_eq!(updated.widget.revision.as_deref(), Some("4"));

        let patch = fake.last_patch_widget.lock().unwrap().clone().unwrap();
        assert_eq!(patch.name, "Key requirements 2027");
        assert_eq!(patch.expected_revision.as_deref(), Some("3"));
        assert_eq!(patch.dashboard_revision.as_deref(), Some("7"));
        assert!(patch.settings.is_none(), "untouched settings are omitted");
        assert_eq!(
            (patch.position.row, patch.position.column),
            (0, 0),
            "the observed cell travels with the patch so the server accepts it"
        );
        assert_eq!((patch.size.rows, patch.size.columns), (1, 1));
    }

    #[tokio::test]
    async fn widget_update_rejects_a_mismatched_response_id_after_apply() {
        let fake = Arc::new(FakeDashboardClient::new());
        widget_fixture(&fake);
        *fake.patch_widget_answer.lock().unwrap() = Some(WriteAnswer::Applied(wire_widget(
            NEW_WIDGET,
            "Renamed",
            Some((0, 0)),
            Some("4"),
        )));

        let error = operations(&fake)
            .update_dashboard_widget(update_params(
                WidgetChanges {
                    name: Some("Renamed".into()),
                    ..Default::default()
                },
                "3",
            ))
            .await
            .expect_err("a representation for another widget cannot be returned as success");

        assert_eq!(error.reason, DashboardReason::WriteResultUnavailable);
        assert_eq!(error.write_outcome, Some(DashboardWriteOutcome::Applied));
        assert_eq!(fake.count("patch_widget"), 1);
    }

    /// An update that supplies settings but no version keeps the stored format
    /// version: the field is omitted, not reset.
    #[tokio::test]
    async fn widget_patch_preserves_settings_version_when_omitted() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&fake);
        *fake.patch_widget_answer.lock().unwrap() = Some(WriteAnswer::Applied(wire_widget(
            WIDGET,
            "Key requirements",
            Some((0, 0)),
            Some("4"),
        )));

        let ops = operations(&fake);
        ops.update_dashboard_widget(update_params(
            WidgetChanges {
                configuration: Some(UpdateWidgetConfiguration::Opaque {
                    settings: WidgetSettingsInput::Value(
                        "{\"queryId\":\"10000000-0000-4000-8000-000000000005\"}".into(),
                    ),
                    settings_version: None,
                }),
                ..Default::default()
            },
            "3",
        ))
        .await
        .expect("reconfigure");

        let patch = fake.last_patch_widget.lock().unwrap().clone().unwrap();
        assert_eq!(
            patch.settings,
            Some("{\"queryId\":\"10000000-0000-4000-8000-000000000005\"}".into())
        );
        assert!(
            patch.settings_version.is_none(),
            "the stored settings version is preserved when the caller does not set one"
        );
        assert_eq!(patch.name, "Key requirements");
    }

    /// A stale widget revision is refused before the PATCH.
    #[tokio::test]
    async fn widget_patch_rejects_stale_etag() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&fake);
        let ops = operations(&fake);
        let error = ops
            .update_dashboard_widget(update_params(
                WidgetChanges {
                    name: Some("Renamed".into()),
                    ..Default::default()
                },
                "9",
            ))
            .await
            .expect_err("stale revision");
        assert_eq!(error.reason, DashboardReason::RevisionConflict);
        assert_eq!(fake.count("patch_widget"), 0);
    }

    #[tokio::test]
    async fn widget_patch_with_the_observed_name_is_a_noop() {
        let fake = Arc::new(FakeDashboardClient::new());
        widget_fixture(&fake);

        let result = operations(&fake)
            .update_dashboard_widget(update_params(
                WidgetChanges {
                    name: Some("Key requirements".into()),
                    ..Default::default()
                },
                "3",
            ))
            .await
            .expect("an equal value is a successful no-op");

        assert!(!result.changed);
        assert_eq!(fake.count("patch_widget"), 0);
    }

    #[tokio::test]
    async fn an_unchanged_widget_size_does_not_depend_on_the_catalog() {
        let fake = Arc::new(FakeDashboardClient::new());
        widget_fixture(&fake);
        fake.widget_types.lock().unwrap().clear();

        let result = operations(&fake)
            .update_dashboard_widget(update_params(
                WidgetChanges {
                    size: Some(Size {
                        rows: 1,
                        columns: 1,
                    }),
                    ..Default::default()
                },
                "3",
            ))
            .await
            .expect("an unchanged size is a no-op even if the type is gone from the catalog");

        assert!(!result.changed);
        assert_eq!(fake.count("get_widget_types"), 0);
        assert_eq!(fake.count("patch_widget"), 0);
    }

    /// Resizing into an occupied cell is refused; the catalog also has to allow
    /// the new size.
    #[tokio::test]
    async fn widget_resize_checks_the_grid_and_the_catalog() {
        let blocked = std::sync::Arc::new(FakeDashboardClient::new());
        blocked.projects.lock().unwrap().push(wire_project());
        blocked.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![
                wire_widget(WIDGET, "Key requirements", Some((0, 0)), Some("3")),
                wire_widget(NEW_WIDGET, "Neighbour", Some((0, 1)), Some("2")),
            ]),
        ));
        blocked
            .widget_types
            .lock()
            .unwrap()
            .push(catalog_entry(vec![(1, 2)], true, true));

        let ops = operations(&blocked);
        let error = ops
            .update_dashboard_widget(update_params(
                WidgetChanges {
                    size: Some(Size {
                        rows: 1,
                        columns: 2,
                    }),
                    ..Default::default()
                },
                "3",
            ))
            .await
            .expect_err("the neighbour occupies the second column");
        assert_eq!(error.reason, DashboardReason::LayoutConflict);
        assert_eq!(blocked.count("patch_widget"), 0);

        let not_allowed = std::sync::Arc::new(FakeDashboardClient::new());
        not_allowed.projects.lock().unwrap().push(wire_project());
        not_allowed.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![wire_widget(
                WIDGET,
                "Key requirements",
                Some((0, 0)),
                Some("3"),
            )]),
        ));
        not_allowed
            .widget_types
            .lock()
            .unwrap()
            .push(catalog_entry(vec![(1, 1)], true, true));
        let ops = operations(&not_allowed);
        let error = ops
            .update_dashboard_widget(update_params(
                WidgetChanges {
                    size: Some(Size {
                        rows: 2,
                        columns: 2,
                    }),
                    ..Default::default()
                },
                "3",
            ))
            .await
            .expect_err("the catalog does not allow 2x2");
        assert_eq!(error.reason, DashboardReason::WidgetTypeUnavailable);
        assert_eq!(not_allowed.count("patch_widget"), 0);
    }

    /// A widget delete needs the exact name and the observed revision.
    #[tokio::test]
    async fn widget_delete_confirms_id_etag_and_name() {
        let wrong_name = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&wrong_name);
        let ops = operations(&wrong_name);
        let error = ops
            .delete_dashboard_widget(DeleteDashboardWidgetParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                widget_id: WIDGET.into(),
                expected_revision: "3".into(),
                confirm_name: "key requirements".into(),
            })
            .await
            .expect_err("a different name must not delete");
        assert_eq!(error.reason, DashboardReason::ConfirmationRequired);
        assert_eq!(wrong_name.count("delete_widget"), 0);

        let wrong_revision = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&wrong_revision);
        let ops = operations(&wrong_revision);
        let error = ops
            .delete_dashboard_widget(DeleteDashboardWidgetParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                widget_id: WIDGET.into(),
                expected_revision: "9".into(),
                confirm_name: "Key requirements".into(),
            })
            .await
            .expect_err("a stale revision must not delete");
        assert_eq!(error.reason, DashboardReason::RevisionConflict);
        assert_eq!(wrong_revision.count("delete_widget"), 0);

        let accepted = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&accepted);
        let ops = operations(&accepted);
        let deleted = ops
            .delete_dashboard_widget(DeleteDashboardWidgetParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                widget_id: WIDGET.into(),
                expected_revision: "3".into(),
                confirm_name: "Key requirements".into(),
            })
            .await
            .expect("delete");
        assert!(deleted.deleted);
        assert_eq!(deleted.widget.widget_id, WIDGET);
        assert_eq!(accepted.count("delete_widget"), 1);
    }

    /// An update that names no field is rejected before any read.
    #[tokio::test]
    async fn widget_update_without_changes_is_rejected() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        let ops = operations(&fake);
        let error = ops
            .update_dashboard_widget(update_params(WidgetChanges::default(), "3"))
            .await
            .expect_err("empty changes");
        assert_eq!(error.reason, DashboardReason::InvalidInput);
        assert!(fake.calls().is_empty());
    }

    /// The dashboard revision cannot stand in for the widget's own revision.
    #[tokio::test]
    async fn widget_patch_requires_its_own_revision_even_when_dashboard_has_one() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![wire_widget(
                WIDGET,
                "Key requirements",
                Some((0, 0)),
                None,
            )]),
        ));
        let ops = operations(&fake);
        let error = ops
            .update_dashboard_widget(update_params(
                WidgetChanges {
                    name: Some("Key requirements 2027".into()),
                    ..Default::default()
                },
                "7",
            ))
            .await
            .expect_err("a parent revision is not the widget's revision");
        assert_eq!(error.reason, DashboardReason::RevisionUnavailable);
        assert_eq!(fake.count("patch_widget"), 0);
    }

    /// Clearing settings is refused: the server accepts the null and keeps the
    /// old payload, so a silent no-op is worse than a classified refusal.
    #[tokio::test]
    async fn widget_settings_cannot_be_cleared_on_an_unsupported_profile() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        widget_fixture(&fake);
        let ops = operations(&fake);
        let error = ops
            .update_dashboard_widget(update_params(
                WidgetChanges {
                    configuration: Some(UpdateWidgetConfiguration::Opaque {
                        settings: WidgetSettingsInput::Null(()),
                        settings_version: None,
                    }),
                    ..Default::default()
                },
                "3",
            ))
            .await
            .expect_err("clearing is not supported");
        assert_eq!(error.reason, DashboardReason::UnsupportedConfiguration);
        assert_eq!(fake.count("patch_widget"), 0);
    }

    /// Widgets without their own revision do not block the delete token: the
    /// layout revision stands in for them.
    #[tokio::test]
    async fn dashboard_delete_token_covers_unrevisioned_widgets() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.dashboards.lock().unwrap().push(wire_dashboard(
            DASHBOARD,
            "Release sync",
            None,
            Some(vec![
                wire_widget(WIDGET, "Key requirements", Some((0, 0)), None),
                wire_widget(NEW_WIDGET, "Team notes", Some((1, 0)), Some("2")),
            ]),
        ));

        let ops = operations(&fake);
        let page = ops
            .get_dashboard(GetDashboardParams {
                scope: Scope::project(PROJECT),
                dashboard_id: DASHBOARD.into(),
                offset: None,
                limit: None,
            })
            .await
            .expect("dashboard");
        let expected = delete_revision_v1(
            fake.base.as_str(),
            &Scope::project(PROJECT),
            DASHBOARD,
            "7",
            &[
                (WIDGET.to_string(), "7".to_string()),
                (NEW_WIDGET.to_string(), "2".to_string()),
            ],
        );
        assert_eq!(
            page.dashboard.delete_revision.as_deref(),
            Some(expected.as_str())
        );

        ops.delete_dashboard(DeleteDashboardParams {
            scope: Scope::project(PROJECT),
            dashboard_id: DASHBOARD.into(),
            expected_delete_revision: expected,
            confirm_name: "Release sync".into(),
        })
        .await
        .expect("delete");
        assert_eq!(fake.count("delete_dashboard"), 1);
    }

    /// A team create response that reports the scope but no group is a
    /// success: the Server leaves `groupId` empty in the POST answer.
    #[tokio::test]
    async fn dashboard_create_accepts_a_team_response_without_a_group() {
        let fake = std::sync::Arc::new(FakeDashboardClient::new());
        fake.projects.lock().unwrap().push(wire_project());
        fake.teams.lock().unwrap().push(TeamRecord {
            id: TEAM.into(),
            name: "Delivery".into(),
            description: None,
        });
        let mut created = wire_dashboard(DASHBOARD, "Release sync", Some(TEAM), Some(vec![]));
        created.team_id = None;
        *fake.create_dashboard_answer.lock().unwrap() = Some(WriteAnswer::Applied(created));

        let ops = operations(&fake);
        let result = ops
            .create_dashboard(CreateDashboardParams {
                scope: Scope::team(PROJECT, TEAM),
                name: "Release sync".into(),
                description: None,
                refresh_enabled: None,
            })
            .await
            .expect("a confirmed team scope is a success");
        assert_eq!(result.dashboard.scope, Scope::team(PROJECT, TEAM));

        // A response that names a different team is still refused.
        let wrong_team = std::sync::Arc::new(FakeDashboardClient::new());
        wrong_team.projects.lock().unwrap().push(wire_project());
        wrong_team.teams.lock().unwrap().push(TeamRecord {
            id: TEAM.into(),
            name: "Delivery".into(),
            description: None,
        });
        *wrong_team.create_dashboard_answer.lock().unwrap() = Some(WriteAnswer::Applied(
            wire_dashboard(DASHBOARD, "Release sync", Some(NEW_WIDGET), Some(vec![])),
        ));
        let ops = operations(&wrong_team);
        let error = ops
            .create_dashboard(CreateDashboardParams {
                scope: Scope::team(PROJECT, TEAM),
                name: "Release sync".into(),
                description: None,
                refresh_enabled: None,
            })
            .await
            .expect_err("a different team is not the requested scope");
        assert_eq!(error.reason, DashboardReason::WriteResultUnavailable);
        assert_eq!(error.write_outcome, Some(DashboardWriteOutcome::Applied));
    }

    #[test]
    fn name_validation_rejects_raw_input_longer_than_the_published_limit() {
        let padded = format!(" {} ", "x".repeat(MAX_NAME_CHARS));
        let error = validated_name(&padded).expect_err("raw input exceeds the public bound");
        assert_eq!(error.reason, DashboardReason::InvalidInput);
    }

    #[test]
    fn text_validation_rejects_raw_input_longer_than_its_published_limit() {
        let padded = format!(" {} ", "x".repeat(MAX_NAME_CHARS));
        let error = validated_text(&padded, "search", MAX_NAME_CHARS)
            .expect_err("raw input exceeds the public bound");
        assert_eq!(error.reason, DashboardReason::InvalidInput);
    }
}
