//! In-memory `DashboardClient` for operation tests.
//!
//! It records every dispatch so a test can assert which upstream reads an
//! operation needed, and it never fabricates a success: an unknown ID is a
//! `not_found`, a write is `unsupported_operation` until a test installs an
//! expectation. The real wire behaviour is covered by
//! `crates/azure_devops_client/tests/dashboard_integration.rs`.

use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use azure_devops_client::dashboard::{
    AddWidgetRequest, ApiVersion, CreateDashboardRequest, DashboardClient, DashboardClientError,
    DashboardRecord, DashboardScope, Mutation, ProjectRecord, RequestDeadline, TeamRecord,
    UpdateDashboardMetadataRequest, UpdateWidgetRequest, WidgetCatalogEntry, WidgetRecord,
};

/// What a faked write answers with.
#[derive(Clone)]
pub(crate) enum WriteAnswer<T> {
    /// The write is applied and described by the given payload.
    Applied(T),
    /// The write is applied without a representation.
    AppliedWithoutResult,
    /// The write is rejected with this classified error.
    Rejected(DashboardClientError),
}

impl<T> WriteAnswer<T> {
    fn into_result(self) -> Result<Mutation<T>, DashboardClientError> {
        match self {
            Self::Applied(value) => Ok(Mutation::Applied(value)),
            Self::AppliedWithoutResult => Ok(Mutation::AppliedWithoutResult),
            Self::Rejected(error) => Err(error),
        }
    }
}

pub(crate) struct FakeDashboardClient {
    pub(crate) api: ApiVersion,
    pub(crate) base: String,
    pub(crate) budget: Duration,
    pub(crate) projects: Mutex<Vec<ProjectRecord>>,
    pub(crate) teams: Mutex<Vec<TeamRecord>>,
    pub(crate) dashboards: Mutex<Vec<DashboardRecord>>,
    pub(crate) widgets: Mutex<Vec<(String, Vec<WidgetRecord>)>>,
    pub(crate) widget_types: Mutex<Vec<WidgetCatalogEntry>>,
    pub(crate) delete_answer: Mutex<Option<DashboardClientError>>,
    pub(crate) create_dashboard_answer: Mutex<Option<WriteAnswer<DashboardRecord>>>,
    pub(crate) replace_dashboard_answer: Mutex<Option<WriteAnswer<DashboardRecord>>>,
    pub(crate) create_widget_answer: Mutex<Option<WriteAnswer<WidgetRecord>>>,
    pub(crate) patch_widget_answer: Mutex<Option<WriteAnswer<WidgetRecord>>>,
    pub(crate) last_create_dashboard: Mutex<Option<CreateDashboardRequest>>,
    pub(crate) last_create_dashboard_scope: Mutex<Option<DashboardScope>>,
    pub(crate) last_replace_dashboard: Mutex<Option<UpdateDashboardMetadataRequest>>,
    pub(crate) last_create_widget: Mutex<Option<AddWidgetRequest>>,
    pub(crate) last_patch_widget: Mutex<Option<UpdateWidgetRequest>>,
    pub(crate) last_team_page: Mutex<Option<(u32, u32)>>,
    calls: Mutex<Vec<&'static str>>,
}

impl Default for FakeDashboardClient {
    fn default() -> Self {
        Self {
            api: ApiVersion::V7_1,
            base: "https://dev.azure.com/demo".to_string(),
            budget: Duration::from_secs(15),
            projects: Mutex::new(Vec::new()),
            teams: Mutex::new(Vec::new()),
            dashboards: Mutex::new(Vec::new()),
            widgets: Mutex::new(Vec::new()),
            widget_types: Mutex::new(Vec::new()),
            delete_answer: Mutex::new(None),
            create_dashboard_answer: Mutex::new(None),
            replace_dashboard_answer: Mutex::new(None),
            create_widget_answer: Mutex::new(None),
            patch_widget_answer: Mutex::new(None),
            last_create_dashboard: Mutex::new(None),
            last_create_dashboard_scope: Mutex::new(None),
            last_replace_dashboard: Mutex::new(None),
            last_create_widget: Mutex::new(None),
            last_patch_widget: Mutex::new(None),
            last_team_page: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
        }
    }
}

impl FakeDashboardClient {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn record(&self, name: &'static str, deadline: &RequestDeadline) {
        deadline.record_request();
        self.calls.lock().expect("fake call log").push(name);
    }

    /// Every dispatch, in order.
    #[cfg(test)]
    pub(crate) fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().expect("fake call log").clone()
    }

    /// How often one operation was dispatched.
    #[cfg(test)]
    pub(crate) fn count(&self, name: &'static str) -> usize {
        self.calls()
            .into_iter()
            .filter(|call| *call == name)
            .count()
    }

    fn missing(what: &str, id: &str) -> DashboardClientError {
        DashboardClientError::not_found(format!("fake: no {what} with id {id}"))
    }
}

#[async_trait]
impl DashboardClient for FakeDashboardClient {
    fn api_version(&self) -> ApiVersion {
        self.api
    }

    fn collection_base(&self) -> &str {
        &self.base
    }

    fn coordinate_basis(&self) -> i32 {
        0
    }

    fn deadline(&self) -> RequestDeadline {
        RequestDeadline::new(self.budget)
    }

    async fn get_project(
        &self,
        project: &str,
        deadline: RequestDeadline,
    ) -> Result<ProjectRecord, DashboardClientError> {
        self.record("get_project", &deadline);
        self.projects
            .lock()
            .expect("fake projects")
            .iter()
            .find(|candidate| {
                candidate.id.eq_ignore_ascii_case(project)
                    || candidate.name.eq_ignore_ascii_case(project)
            })
            .cloned()
            .ok_or_else(|| Self::missing("project", project))
    }

    async fn list_teams(
        &self,
        _project_id: &str,
        top: u32,
        skip: u32,
        deadline: RequestDeadline,
    ) -> Result<Vec<TeamRecord>, DashboardClientError> {
        self.record("list_teams", &deadline);
        *self.last_team_page.lock().expect("fake team page") = Some((top, skip));
        let teams = self.teams.lock().expect("fake teams");
        let value: Vec<TeamRecord> = teams
            .iter()
            .skip(skip as usize)
            .take(top as usize)
            .cloned()
            .collect();
        Ok(value)
    }

    async fn get_team(
        &self,
        _project_id: &str,
        team_id: &str,
        deadline: RequestDeadline,
    ) -> Result<TeamRecord, DashboardClientError> {
        self.record("get_team", &deadline);
        self.teams
            .lock()
            .expect("fake teams")
            .iter()
            .find(|team| team.id.eq_ignore_ascii_case(team_id))
            .cloned()
            .ok_or_else(|| Self::missing("team", team_id))
    }

    async fn list_dashboards(
        &self,
        _project_id: &str,
        deadline: RequestDeadline,
    ) -> Result<Vec<DashboardRecord>, DashboardClientError> {
        self.record("list_dashboards", &deadline);
        let dashboards = self.dashboards.lock().expect("fake dashboards");
        Ok(dashboards.clone())
    }

    async fn get_dashboard(
        &self,
        _scope: &DashboardScope,
        dashboard_id: &str,
        deadline: RequestDeadline,
    ) -> Result<DashboardRecord, DashboardClientError> {
        self.record("get_dashboard", &deadline);
        self.dashboards
            .lock()
            .expect("fake dashboards")
            .iter()
            .find(|dashboard| dashboard.id.eq_ignore_ascii_case(dashboard_id))
            .cloned()
            .ok_or_else(|| Self::missing("dashboard", dashboard_id))
    }

    async fn create_dashboard(
        &self,
        scope: &DashboardScope,
        body: &CreateDashboardRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<DashboardRecord>, DashboardClientError> {
        self.record("create_dashboard", &deadline);
        *self.last_create_dashboard.lock().expect("fake create body") = Some(body.clone());
        *self
            .last_create_dashboard_scope
            .lock()
            .expect("fake create scope") = Some(scope.clone());
        match self
            .create_dashboard_answer
            .lock()
            .expect("fake create answer")
            .clone()
        {
            Some(answer) => answer.into_result(),
            None => Err(DashboardClientError::unsupported_operation(
                "fake: create_dashboard has no installed answer",
            )),
        }
    }

    async fn replace_dashboard_metadata(
        &self,
        _scope: &DashboardScope,
        _dashboard_id: &str,
        body: &UpdateDashboardMetadataRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<DashboardRecord>, DashboardClientError> {
        self.record("replace_dashboard_metadata", &deadline);
        *self
            .last_replace_dashboard
            .lock()
            .expect("fake replace body") = Some(body.clone());
        match self
            .replace_dashboard_answer
            .lock()
            .expect("fake replace answer")
            .clone()
        {
            Some(answer) => answer.into_result(),
            None => Err(DashboardClientError::unsupported_operation(
                "fake: replace_dashboard_metadata has no installed answer",
            )),
        }
    }

    async fn delete_dashboard(
        &self,
        _scope: &DashboardScope,
        _dashboard_id: &str,
        deadline: RequestDeadline,
    ) -> Result<(), DashboardClientError> {
        self.record("delete_dashboard", &deadline);
        match self.delete_answer.lock().expect("fake delete").as_ref() {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    async fn get_widgets(
        &self,
        _scope: &DashboardScope,
        dashboard_id: &str,
        deadline: RequestDeadline,
    ) -> Result<Vec<WidgetRecord>, DashboardClientError> {
        self.record("get_widgets", &deadline);
        let widgets = self.widgets.lock().expect("fake widgets");
        let value = widgets
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(dashboard_id))
            .map(|(_, items)| items.clone())
            .unwrap_or_default();
        Ok(value)
    }

    async fn get_widget(
        &self,
        _scope: &DashboardScope,
        dashboard_id: &str,
        widget_id: &str,
        deadline: RequestDeadline,
    ) -> Result<WidgetRecord, DashboardClientError> {
        self.record("get_widget", &deadline);
        let in_collection = {
            let widgets = self.widgets.lock().expect("fake widgets");
            widgets
                .iter()
                .find(|(id, _)| id.eq_ignore_ascii_case(dashboard_id))
                .and_then(|(_, items)| {
                    items
                        .iter()
                        .find(|widget| widget.id.eq_ignore_ascii_case(widget_id))
                        .cloned()
                })
        };
        let embedded = || {
            self.dashboards
                .lock()
                .expect("fake dashboards")
                .iter()
                .find(|dashboard| dashboard.id.eq_ignore_ascii_case(dashboard_id))
                .and_then(|dashboard| {
                    dashboard.widgets.as_ref().and_then(|widgets| {
                        widgets
                            .iter()
                            .find(|widget| widget.id.eq_ignore_ascii_case(widget_id))
                            .cloned()
                    })
                })
        };
        in_collection
            .or_else(embedded)
            .ok_or_else(|| Self::missing("widget", widget_id))
    }

    async fn create_widget(
        &self,
        _scope: &DashboardScope,
        _dashboard_id: &str,
        body: &AddWidgetRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<WidgetRecord>, DashboardClientError> {
        self.record("create_widget", &deadline);
        *self
            .last_create_widget
            .lock()
            .expect("fake create widget body") = Some(body.clone());
        match self
            .create_widget_answer
            .lock()
            .expect("fake create widget answer")
            .clone()
        {
            Some(answer) => answer.into_result(),
            None => Err(DashboardClientError::unsupported_operation(
                "fake: create_widget has no installed answer",
            )),
        }
    }

    async fn patch_widget(
        &self,
        _scope: &DashboardScope,
        _dashboard_id: &str,
        _widget_id: &str,
        body: &UpdateWidgetRequest,
        deadline: RequestDeadline,
    ) -> Result<Mutation<WidgetRecord>, DashboardClientError> {
        self.record("patch_widget", &deadline);
        *self
            .last_patch_widget
            .lock()
            .expect("fake patch widget body") = Some(body.clone());
        match self
            .patch_widget_answer
            .lock()
            .expect("fake patch widget answer")
            .clone()
        {
            Some(answer) => answer.into_result(),
            None => Err(DashboardClientError::unsupported_operation(
                "fake: patch_widget has no installed answer",
            )),
        }
    }

    async fn delete_widget(
        &self,
        _scope: &DashboardScope,
        _dashboard_id: &str,
        _widget_id: &str,
        deadline: RequestDeadline,
    ) -> Result<(), DashboardClientError> {
        self.record("delete_widget", &deadline);
        match self.delete_answer.lock().expect("fake delete").as_ref() {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    async fn get_widget_types(
        &self,
        _project_id: &str,
        deadline: RequestDeadline,
    ) -> Result<Vec<WidgetCatalogEntry>, DashboardClientError> {
        self.record("get_widget_types", &deadline);
        Ok(self.widget_types.lock().expect("fake widget types").clone())
    }
}
