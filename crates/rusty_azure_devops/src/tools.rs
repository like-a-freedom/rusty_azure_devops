use rmcp::Json;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, GetSkillRequestParams, GetSkillResult, ListResourcesResult, ListSkillsResult,
    PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
};
use rmcp::{ErrorData, RoleServer, service::RequestContext};

use rmcp::{tool, tool_handler, tool_router};
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use std::borrow::Cow;
use std::future::Future;

use crate::domain::pull_request::{
    AbandonPullRequestParams, AddPullRequestReviewerParams, CompletePullRequestParams,
    CreatePullRequestParams, CreatePullRequestThreadParams, DeletePullRequestCommentParams,
    GetPullRequestChecksParams, GetPullRequestDiffParams, GetPullRequestParams,
    GetPullRequestThreadParams, LinkPullRequestWorkItemParams, ListBranchesParams,
    ListPullRequestChangesParams, ListPullRequestCommitsParams, ListPullRequestIterationsParams,
    ListPullRequestReviewersParams, ListPullRequestThreadsParams, ListPullRequestWorkItemsParams,
    ListPullRequestsParams, ListRepositoriesParams, PrError, PullRequestToolResult,
    ReactivatePullRequestParams, RemovePullRequestReviewerParams, ReplyPullRequestCommentParams,
    SetPullRequestAutoCompleteParams, SetPullRequestDraftParams, UnlinkPullRequestWorkItemParams,
    UpdatePullRequestCommentParams, UpdatePullRequestParams, UpdatePullRequestThreadParams,
    VotePullRequestParams, Write,
};
use crate::domain::*;
use crate::operations::{
    CommentOperations, DashboardOperations, LinkOperations, ProjectLookup, PullRequestOperations,
    QueryOperations, WorkItemOperations,
};

mod skills;

/// Single source of truth for MCP tool names. The parity test in
/// `tests/schema_validation.rs` asserts that every CLI command maps to a
/// tool here, but not every tool must have a CLI mirror.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    GetStatus,
    ListProjects,
    GetWorkItem,
    CreateWorkItem,
    UpdateWorkItem,
    ManageWorkItemLink,
    SearchWorkItems,
    GetWorkitemComments,
    GetQueryResults,
    AddComment,
    ListTeams,
    ListDashboards,
    GetDashboard,
    CreateDashboard,
    UpdateDashboard,
    DeleteDashboard,
    ListDashboardWidgetTypes,
    GetDashboardWidget,
    AddDashboardWidget,
    UpdateDashboardWidget,
    DeleteDashboardWidget,
    ListRepositories,
    ListBranches,
    ListPullRequests,
    GetPullRequest,
    CreatePullRequest,
    UpdatePullRequest,
    AbandonPullRequest,
    ReactivatePullRequest,
    ListPullRequestThreads,
    GetPullRequestThread,
    CreatePullRequestThread,
    ReplyPullRequestComment,
    UpdatePullRequestComment,
    DeletePullRequestComment,
    UpdatePullRequestThread,
    ListPullRequestCommits,
    ListPullRequestIterations,
    ListPullRequestChanges,
    GetPullRequestDiff,
    ListPullRequestReviewers,
    AddPullRequestReviewer,
    RemovePullRequestReviewer,
    VotePullRequest,
    ListPullRequestWorkItems,
    LinkPullRequestWorkItem,
    UnlinkPullRequestWorkItem,
    GetPullRequestChecks,
    SetPullRequestDraft,
    SetPullRequestAutoComplete,
    CompletePullRequest,
}

impl Tool {
    /// All tool names in display order.
    pub const ALL: &'static [Tool] = &[
        Tool::GetStatus,
        Tool::ListProjects,
        Tool::GetWorkItem,
        Tool::CreateWorkItem,
        Tool::UpdateWorkItem,
        Tool::ManageWorkItemLink,
        Tool::SearchWorkItems,
        Tool::GetWorkitemComments,
        Tool::GetQueryResults,
        Tool::AddComment,
        Tool::ListTeams,
        Tool::ListDashboards,
        Tool::GetDashboard,
        Tool::CreateDashboard,
        Tool::UpdateDashboard,
        Tool::DeleteDashboard,
        Tool::ListDashboardWidgetTypes,
        Tool::GetDashboardWidget,
        Tool::AddDashboardWidget,
        Tool::UpdateDashboardWidget,
        Tool::DeleteDashboardWidget,
        Tool::ListRepositories,
        Tool::ListBranches,
        Tool::ListPullRequests,
        Tool::GetPullRequest,
        Tool::CreatePullRequest,
        Tool::UpdatePullRequest,
        Tool::AbandonPullRequest,
        Tool::ReactivatePullRequest,
        Tool::ListPullRequestThreads,
        Tool::GetPullRequestThread,
        Tool::CreatePullRequestThread,
        Tool::ReplyPullRequestComment,
        Tool::UpdatePullRequestComment,
        Tool::DeletePullRequestComment,
        Tool::UpdatePullRequestThread,
        Tool::ListPullRequestCommits,
        Tool::ListPullRequestIterations,
        Tool::ListPullRequestChanges,
        Tool::GetPullRequestDiff,
        Tool::ListPullRequestReviewers,
        Tool::AddPullRequestReviewer,
        Tool::RemovePullRequestReviewer,
        Tool::VotePullRequest,
        Tool::ListPullRequestWorkItems,
        Tool::LinkPullRequestWorkItem,
        Tool::UnlinkPullRequestWorkItem,
        Tool::GetPullRequestChecks,
        Tool::SetPullRequestDraft,
        Tool::SetPullRequestAutoComplete,
        Tool::CompletePullRequest,
    ];

    /// Tool names as a comma-separated string.
    pub fn all_names() -> String {
        Self::ALL
            .iter()
            .map(|t| t.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The MCP tool name string.
    pub fn as_str(&self) -> &'static str {
        match self {
            Tool::GetStatus => "get_status",
            Tool::ListProjects => "list_projects",
            Tool::GetWorkItem => "get_work_item",
            Tool::CreateWorkItem => "create_work_item",
            Tool::UpdateWorkItem => "update_work_item",
            Tool::ManageWorkItemLink => "manage_work_item_link",
            Tool::SearchWorkItems => "search_work_items",
            Tool::GetWorkitemComments => "get_workitem_comments",
            Tool::GetQueryResults => "get_query_results",
            Tool::AddComment => "add_comment",
            Tool::ListTeams => "list_teams",
            Tool::ListDashboards => "list_dashboards",
            Tool::GetDashboard => "get_dashboard",
            Tool::CreateDashboard => "create_dashboard",
            Tool::UpdateDashboard => "update_dashboard",
            Tool::DeleteDashboard => "delete_dashboard",
            Tool::ListDashboardWidgetTypes => "list_dashboard_widget_types",
            Tool::GetDashboardWidget => "get_dashboard_widget",
            Tool::AddDashboardWidget => "add_dashboard_widget",
            Tool::UpdateDashboardWidget => "update_dashboard_widget",
            Tool::DeleteDashboardWidget => "delete_dashboard_widget",
            Tool::ListRepositories => "list_repositories",
            Tool::ListBranches => "list_branches",
            Tool::ListPullRequests => "list_pull_requests",
            Tool::GetPullRequest => "get_pull_request",
            Tool::CreatePullRequest => "create_pull_request",
            Tool::UpdatePullRequest => "update_pull_request",
            Tool::AbandonPullRequest => "abandon_pull_request",
            Tool::ReactivatePullRequest => "reactivate_pull_request",
            Tool::ListPullRequestThreads => "list_pull_request_threads",
            Tool::GetPullRequestThread => "get_pull_request_thread",
            Tool::CreatePullRequestThread => "create_pull_request_thread",
            Tool::ReplyPullRequestComment => "reply_pull_request_comment",
            Tool::UpdatePullRequestComment => "update_pull_request_comment",
            Tool::DeletePullRequestComment => "delete_pull_request_comment",
            Tool::UpdatePullRequestThread => "update_pull_request_thread",
            Tool::ListPullRequestCommits => "list_pull_request_commits",
            Tool::ListPullRequestIterations => "list_pull_request_iterations",
            Tool::ListPullRequestChanges => "list_pull_request_changes",
            Tool::GetPullRequestDiff => "get_pull_request_diff",
            Tool::ListPullRequestReviewers => "list_pull_request_reviewers",
            Tool::AddPullRequestReviewer => "add_pull_request_reviewer",
            Tool::RemovePullRequestReviewer => "remove_pull_request_reviewer",
            Tool::VotePullRequest => "vote_pull_request",
            Tool::ListPullRequestWorkItems => "list_pull_request_work_items",
            Tool::LinkPullRequestWorkItem => "link_pull_request_work_item",
            Tool::UnlinkPullRequestWorkItem => "unlink_pull_request_work_item",
            Tool::GetPullRequestChecks => "get_pull_request_checks",
            Tool::SetPullRequestDraft => "set_pull_request_draft",
            Tool::SetPullRequestAutoComplete => "set_pull_request_auto_complete",
            Tool::CompletePullRequest => "complete_pull_request",
        }
    }
}

/// Serialize the shared envelope. A serialization failure cannot happen for
/// these types, but a server must not panic, so it degrades to a refusal.
fn dashboard_result<T: Serialize + JsonSchema>(
    result: Result<T, DashboardError>,
) -> CallToolResult {
    match result {
        Ok(data) => CallToolResult::structured(envelope_json(DashboardToolResult::success(data))),
        Err(error) => CallToolResult::structured_error(envelope_json(
            DashboardToolResult::<T>::failure(&error),
        )),
    }
}

fn envelope_json<T: Serialize>(envelope: DashboardToolResult<T>) -> serde_json::Value {
    serde_json::to_value(envelope).unwrap_or_else(|_| {
        serde_json::json!({
            "ok": false,
            "reason": "configuration_error",
            "detail": "the result could not be serialized",
            "hint": "Read the target to verify its state before attempting another write.",
        })
    })
}

/// Capture dashboard DTO decoding failures so they can use the same structured
/// result envelope as domain validation errors. The schema remains the DTO's
/// schema, so the public MCP contract is unchanged.
struct DashboardParameters<T>(Result<T, DashboardError>);

fn reject_implicit_nulls(value: &serde_json::Value, path: &str) -> Result<(), DashboardError> {
    match value {
        serde_json::Value::Null if path.ends_with(".configuration.settings") => Ok(()),
        serde_json::Value::Null => Err(DashboardError::invalid_input(
            path,
            "must be omitted instead of null",
        )),
        serde_json::Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                reject_implicit_nulls(item, &format!("{path}[{index}]"))?;
            }
            Ok(())
        }
        serde_json::Value::Object(fields) => {
            for (name, value) in fields {
                reject_implicit_nulls(value, &format!("{path}.{name}"))?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

impl<'de, T> Deserialize<'de> for DashboardParameters<T>
where
    T: DeserializeOwned,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        let params = reject_implicit_nulls(&value, "arguments").and_then(|()| {
            serde_json::from_value(value).map_err(|error| {
                DashboardError::invalid_input(
                    "arguments",
                    format!("cannot decode arguments: {error}"),
                )
            })
        });
        Ok(Self(params))
    }
}

impl<T: JsonSchema> JsonSchema for DashboardParameters<T> {
    fn schema_name() -> Cow<'static, str> {
        T::schema_name()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        T::json_schema(generator)
    }
}

async fn dashboard_call<T, R, F, Fut>(
    params: Result<T, DashboardError>,
    operation: F,
) -> Result<R, DashboardError>
where
    F: FnOnce(T) -> Fut,
    Fut: Future<Output = Result<R, DashboardError>>,
{
    match params {
        Ok(params) => operation(params).await,
        Err(error) => Err(error),
    }
}

fn pull_request_result<T: Serialize + JsonSchema>(result: Result<T, PrError>) -> CallToolResult {
    match result {
        Ok(data) => CallToolResult::structured(pull_request_envelope_json(
            PullRequestToolResult::success(data),
        )),
        Err(error) => CallToolResult::structured_error(pull_request_envelope_json(
            PullRequestToolResult::<T>::failure(&error),
        )),
    }
}

fn pull_request_written_result<T: Serialize + JsonSchema>(
    result: Result<Write<T>, PrError>,
) -> CallToolResult {
    match result {
        Ok(written) => CallToolResult::structured(pull_request_envelope_json(
            PullRequestToolResult::success_written(written),
        )),
        Err(error) => CallToolResult::structured_error(pull_request_envelope_json(
            PullRequestToolResult::<T>::failure(&error),
        )),
    }
}

fn pull_request_envelope_json<T: Serialize>(
    envelope: PullRequestToolResult<T>,
) -> serde_json::Value {
    serde_json::to_value(envelope).unwrap_or_else(|_| {
        serde_json::json!({
            "ok": false,
            "reason": "configuration_error",
            "detail": "the result could not be serialized",
            "hint": "Read the target to verify its state before attempting another write.",
        })
    })
}

/// Capture pull request DTO decoding failures so they use the shared
/// structured refusal envelope while keeping the DTO's schema.
struct PullRequestParameters<T>(Result<T, PrError>);

fn reject_pull_request_nulls(value: &serde_json::Value, path: &str) -> Result<(), PrError> {
    match value {
        serde_json::Value::Null => Err(PrError::invalid_input(
            path,
            "must be omitted instead of null",
        )),
        serde_json::Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                reject_pull_request_nulls(item, &format!("{path}[{index}]"))?;
            }
            Ok(())
        }
        serde_json::Value::Object(fields) => {
            for (name, value) in fields {
                reject_pull_request_nulls(value, &format!("{path}.{name}"))?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

impl<'de, T> Deserialize<'de> for PullRequestParameters<T>
where
    T: DeserializeOwned,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        let params = reject_pull_request_nulls(&value, "arguments").and_then(|()| {
            serde_json::from_value(value).map_err(|error| {
                PrError::invalid_input("arguments", format!("cannot decode arguments: {error}"))
            })
        });
        Ok(Self(params))
    }
}

impl<T: JsonSchema> JsonSchema for PullRequestParameters<T> {
    fn schema_name() -> Cow<'static, str> {
        T::schema_name()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        T::json_schema(generator)
    }
}

async fn pull_request_call<T, R, F, Fut>(
    params: Result<T, PrError>,
    operation: F,
) -> Result<R, PrError>
where
    F: FnOnce(T) -> Fut,
    Fut: Future<Output = Result<R, PrError>>,
{
    match params {
        Ok(params) => operation(params).await,
        Err(error) => Err(error),
    }
}

#[derive(Clone)]
pub struct AdoMcpHandler {
    work_items: WorkItemOperations,
    links: LinkOperations,
    comments: CommentOperations,
    projects: ProjectLookup,
    queries: QueryOperations,
    dashboards: DashboardOperations,
    pull_requests: PullRequestOperations,
    #[allow(dead_code)]
    tool_router: rmcp::handler::server::tool::ToolRouter<AdoMcpHandler>,
}

impl AdoMcpHandler {
    pub fn new(
        work_items: WorkItemOperations,
        links: LinkOperations,
        comments: CommentOperations,
        projects: ProjectLookup,
        queries: QueryOperations,
        dashboards: DashboardOperations,
        pull_requests: PullRequestOperations,
    ) -> Self {
        Self {
            work_items,
            links,
            comments,
            projects,
            queries,
            dashboards,
            pull_requests,
            tool_router: Self::tool_router(),
        }
    }
}

#[tool_router]
impl AdoMcpHandler {
    #[tool(
        name = "get_status",
        description = "Check connectivity, project count, and the configured default project.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    pub(crate) async fn get_status(
        &self,
        params: Parameters<GetStatusParams>,
    ) -> Result<Json<StatusResult>, String> {
        Ok(Json(
            self.projects
                .get_status(params.0)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }

    #[tool(
        name = "list_projects",
        description = "List Azure DevOps projects with optional pagination.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    pub(crate) async fn list_projects(
        &self,
        params: Parameters<ListProjectsParams>,
    ) -> Result<Json<ListProjectsResult>, String> {
        Ok(Json(
            self.projects
                .list_projects(params.0)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }

    #[tool(
        name = "create_work_item",
        description = "Create a work item with fields including System.Title, optional relations and follow-up comments. After an uncertain outcome, use search_work_items before retrying.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    pub(crate) async fn create_work_item(
        &self,
        params: Parameters<CreateWorkItemParams>,
    ) -> Result<Json<CreateWorkItemResult>, String> {
        Ok(Json(
            self.work_items
                .create_work_item(params.0)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }

    #[tool(
        name = "update_work_item",
        description = "Apply JSON Patch or replace tags. Read the work item with get_work_item and pass its revision as expected_rev. After a conflict, read again before editing.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    pub(crate) async fn update_work_item(
        &self,
        params: Parameters<UpdateWorkItemParams>,
    ) -> Result<Json<GetWorkItemResult>, String> {
        Ok(Json(
            self.work_items
                .update_work_item(params.0)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }

    #[tool(
        name = "manage_work_item_link",
        description = "Add or remove a relation from a work item to another work item or a URL.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    pub(crate) async fn manage_work_item_link(
        &self,
        params: Parameters<ManageWorkItemLinkParams>,
    ) -> Result<Json<ManageWorkItemLinkResult>, String> {
        Ok(Json(
            self.links
                .manage_work_item_link(params.0)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }

    #[tool(
        name = "search_work_items",
        description = "Find work items with ad hoc WIQL. Omitting wiql returns no matches. Request details for fields. For a saved query use get_query_results.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    pub(crate) async fn search_work_items(
        &self,
        params: Parameters<SearchWorkItemsParams>,
    ) -> Result<Json<SearchWorkItemsResult>, String> {
        Ok(Json(
            self.work_items
                .search_work_items(params.0)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }

    #[tool(
        name = "get_work_item",
        description = "Read a work item by ID. Request extra fields, relations, or discussion when needed.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    pub(crate) async fn get_work_item(
        &self,
        params: Parameters<GetWorkItemParams>,
    ) -> Result<Json<GetWorkItemResult>, String> {
        Ok(Json(
            self.work_items
                .get_work_item(params.0)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }

    #[tool(
        name = "get_workitem_comments",
        description = "Read work item discussion with authors and timestamps. For pull request review use list_pull_request_threads.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    pub(crate) async fn get_workitem_comments(
        &self,
        params: Parameters<GetWorkitemCommentsParams>,
    ) -> Result<Json<GetWorkitemCommentsResult>, String> {
        Ok(Json(
            self.comments
                .get_workitem_comments(params.0)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }

    #[tool(
        name = "get_query_results",
        description = "Run a saved query by URL or project and query_id. Page through IDs with offset and limit. For ad hoc WIQL use search_work_items.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    pub(crate) async fn get_query_results(
        &self,
        params: Parameters<GetQueryParams>,
    ) -> Result<Json<GetQueryResult>, String> {
        Ok(Json(
            self.queries
                .get_query(params.0)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }

    #[tool(
        name = "add_comment",
        description = "Post one work item comment. On Server, an unsupported Comments route can fall back to System.History. After a lost response check get_workitem_comments and history before retrying.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        )
    )]
    pub(crate) async fn add_comment(
        &self,
        params: Parameters<AddCommentParams>,
    ) -> Result<Json<AddCommentResult>, String> {
        Ok(Json(
            self.comments
                .add_comment(params.0)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }

    #[tool(
        name = "list_teams",
        description = "List visible teams in a project. Use the returned project and team IDs for team dashboard scope.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DashboardToolResult<ListTeamsResult>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_teams(
        &self,
        params: Parameters<DashboardParameters<ListTeamsParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(dashboard_result(
            dashboard_call(params.0.0, |params| self.dashboards.list_teams(params)).await,
        ))
    }

    #[tool(
        name = "list_dashboards",
        description = "Find visible dashboards by project, scope, or name. Carry the returned scope and ID forward, since names can repeat.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DashboardToolResult<ListDashboardsResult>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_dashboards(
        &self,
        params: Parameters<DashboardParameters<ListDashboardsParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(dashboard_result(
            dashboard_call(params.0.0, |params| self.dashboards.list_dashboards(params)).await,
        ))
    }

    #[tool(
        name = "get_dashboard",
        description = "Read dashboard metadata and a page of widget layout. Use get_dashboard_widget to read widget settings.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DashboardToolResult<GetDashboardResult>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn get_dashboard(
        &self,
        params: Parameters<DashboardParameters<GetDashboardParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(dashboard_result(
            dashboard_call(params.0.0, |params| self.dashboards.get_dashboard(params)).await,
        ))
    }

    #[tool(
        name = "create_dashboard",
        description = "Create an empty project or team dashboard. Use the returned scope and ID to add widgets.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DashboardToolResult<CreateDashboardResult>>(),
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn create_dashboard(
        &self,
        params: Parameters<DashboardParameters<CreateDashboardParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(dashboard_result(
            dashboard_call(params.0.0, |params| {
                self.dashboards.create_dashboard(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "update_dashboard",
        description = "Change a dashboard’s name, description, or automatic refresh at an observed revision. Use widget tools for layout and settings.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DashboardToolResult<UpdateDashboardResult>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn update_dashboard(
        &self,
        params: Parameters<DashboardParameters<UpdateDashboardParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(dashboard_result(
            dashboard_call(params.0.0, |params| {
                self.dashboards.update_dashboard(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "delete_dashboard",
        description = "Delete a dashboard and all its widgets. Read its exact name and delete revision first.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DashboardToolResult<DeleteDashboardResult>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn delete_dashboard(
        &self,
        params: Parameters<DashboardParameters<DeleteDashboardParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(dashboard_result(
            dashboard_call(params.0.0, |params| {
                self.dashboards.delete_dashboard(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "list_dashboard_widget_types",
        description = "Find widget contribution IDs, allowed sizes, and configuration modes in the project catalog.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DashboardToolResult<ListDashboardWidgetTypesResult>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_dashboard_widget_types(
        &self,
        params: Parameters<DashboardParameters<ListDashboardWidgetTypesParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(dashboard_result(
            dashboard_call(params.0.0, |params| {
                self.dashboards.list_dashboard_widget_types(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "get_dashboard_widget",
        description = "Read a widget and its revision. Request its settings only when needed.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DashboardToolResult<GetDashboardWidgetResult>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn get_dashboard_widget(
        &self,
        params: Parameters<DashboardParameters<GetDashboardWidgetParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(dashboard_result(
            dashboard_call(params.0.0, |params| {
                self.dashboards.get_dashboard_widget(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "add_dashboard_widget",
        description = "Add a catalog widget at a grid position. Look up its contribution ID, size, and configuration mode first.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DashboardToolResult<AddDashboardWidgetResult>>(),
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn add_dashboard_widget(
        &self,
        params: Parameters<DashboardParameters<AddDashboardWidgetParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(dashboard_result(
            dashboard_call(params.0.0, |params| {
                self.dashboards.add_dashboard_widget(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "update_dashboard_widget",
        description = "Rename, move, resize, or configure a widget at an observed revision. Moves check the grid and size changes also check the catalog.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DashboardToolResult<UpdateDashboardWidgetResult>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn update_dashboard_widget(
        &self,
        params: Parameters<DashboardParameters<UpdateDashboardWidgetParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(dashboard_result(
            dashboard_call(params.0.0, |params| {
                self.dashboards.update_dashboard_widget(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "delete_dashboard_widget",
        description = "Remove a widget from its dashboard. Read its exact name and revision first.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<DashboardToolResult<DeleteDashboardWidgetResult>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn delete_dashboard_widget(
        &self,
        params: Parameters<DashboardParameters<DeleteDashboardWidgetParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(dashboard_result(
            dashboard_call(params.0.0, |params| {
                self.dashboards.delete_dashboard_widget(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "list_repositories",
        description = "List Git repositories in an Azure DevOps project. Use the returned repository ID or name for branch and pull request tools.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Page<crate::domain::pull_request::Repository>>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_repositories(
        &self,
        params: Parameters<PullRequestParameters<ListRepositoriesParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.list_repositories(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "list_branches",
        description = "List branches under refs/heads/ in a Git repository with their full commit object IDs. Optionally filter by a branch name prefix.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Page<crate::domain::pull_request::Branch>>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_branches(
        &self,
        params: Parameters<PullRequestParameters<ListBranchesParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.list_branches(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "list_pull_requests",
        description = "Search pull requests in a project, optionally in one repository. Defaults to active pull requests. Filter by status, creator, reviewer, source and target branch. Descriptions are 400-character previews; use get_pull_request for the full text.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Page<crate::domain::pull_request::PullRequestSummary>>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_pull_requests(
        &self,
        params: Parameters<PullRequestParameters<ListPullRequestsParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.list_pull_requests(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "get_pull_request",
        description = "Read one pull request by ID with its full description, source and target commits, merge status, reviewers and completion settings.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::PullRequest>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn get_pull_request(
        &self,
        params: Parameters<PullRequestParameters<GetPullRequestParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.get_pull_request(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "create_pull_request",
        description = "Create a pull request between two existing branches of one repository. Source and target must already exist and no active pull request may connect the pair. It is published unless draft is true. The write is sent once; a lost response is reported as an unknown outcome, so search by branch pair instead of repeating the create.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::PullRequest>>(),
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn create_pull_request(
        &self,
        params: Parameters<PullRequestParameters<CreatePullRequestParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.create_pull_request(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "update_pull_request",
        description = "Edit the title, description or target branch of an active pull request. Supply at least one field; only supplied fields change; an empty description clears it. The source branch is immutable. The update is sent once; a lost response is an unknown outcome, so read the pull request before editing again.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::PullRequest>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn update_pull_request(
        &self,
        params: Parameters<PullRequestParameters<UpdatePullRequestParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.update_pull_request(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "abandon_pull_request",
        description = "Abandon an active pull request. It is kept, never deleted, and can be reactivated. Requires confirm=true; without it the call is refused with confirmation_required and nothing is written.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::PullRequest>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn abandon_pull_request(
        &self,
        params: Parameters<PullRequestParameters<AbandonPullRequestParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.abandon_pull_request(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "reactivate_pull_request",
        description = "Reactivate an abandoned pull request. It returns to active status with the same ID and history. Completed pull requests are terminal and cannot be reactivated.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::PullRequest>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn reactivate_pull_request(
        &self,
        params: Parameters<PullRequestParameters<ReactivatePullRequestParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.reactivate_pull_request(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "list_pull_request_threads",
        description = "List review threads of a pull request with their comments, authors, parent links and code anchors. Deleted thread content is hidden. Fully deleted threads are omitted unless include_deleted is true. Status filtering and paging are applied locally.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Page<crate::domain::pull_request::Thread>>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_pull_request_threads(
        &self,
        params: Parameters<PullRequestParameters<ListPullRequestThreadsParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.list_pull_request_threads(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "get_pull_request_thread",
        description = "Read one review thread with its comments, system events and code anchor. Upstream thread statuses and deleted-comment tombstones are preserved; deleted content is hidden.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Thread>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn get_pull_request_thread(
        &self,
        params: Parameters<PullRequestParameters<GetPullRequestThreadParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.get_pull_request_thread(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "create_pull_request_thread",
        description = "Start a review thread on an active pull request with one text comment. Omit anchor for a general thread, or supply all nine anchor fields (iteration, compare_to, change_tracking_id, path, side, start_line, start_offset, end_line, end_offset) to anchor to a reviewed revision; stale iterations or mismatched paths are refused before posting. The write is sent once; a lost response is an unknown outcome, so read the threads before posting again.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Thread>>(),
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn create_pull_request_thread(
        &self,
        params: Parameters<PullRequestParameters<CreatePullRequestThreadParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.create_pull_request_thread(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "reply_pull_request_comment",
        description = "Reply to a live text comment in a review thread of an active pull request. The parent comment must belong to the thread. The reply is sent once; a lost response is an unknown outcome, so read the thread before posting again.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::ReviewComment>>(),
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn reply_pull_request_comment(
        &self,
        params: Parameters<PullRequestParameters<ReplyPullRequestCommentParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.reply_pull_request_comment(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "update_pull_request_comment",
        description = "Edit the content of your own live text comment in an active pull request thread. System events, deleted comments and other authors' comments are refused. The edit is sent once; a lost response is an unknown outcome.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::ReviewComment>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn update_pull_request_comment(
        &self,
        params: Parameters<PullRequestParameters<UpdatePullRequestCommentParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.update_pull_request_comment(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "delete_pull_request_comment",
        description = "Delete your own live text comment in an active pull request thread. Requires confirm=true. The comment may remain as a tombstone or disappear with the last visible comment. The delete is sent once; a lost response is an unknown outcome.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::CommentAck>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn delete_pull_request_comment(
        &self,
        params: Parameters<PullRequestParameters<DeletePullRequestCommentParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.delete_pull_request_comment(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "update_pull_request_thread",
        description = "Resolve, reopen or otherwise change the status of a review thread (active, fixed, wontFix, closed, byDesign, pending). The PATCH sends only status and requires an active pull request; a deleted thread is refused. The write is sent once.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Thread>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn update_pull_request_thread(
        &self,
        params: Parameters<PullRequestParameters<UpdatePullRequestThreadParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.update_pull_request_thread(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "list_pull_request_commits",
        description = "List the commits that belong to a pull request, with their full SHA-1, author, committer, message and subject. Paging is local over the commit list.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Page<crate::domain::pull_request::Commit>>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_pull_request_commits(
        &self,
        params: Parameters<PullRequestParameters<ListPullRequestCommitsParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.list_pull_request_commits(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "list_pull_request_iterations",
        description = "List the iterations of a pull request with their source, target and common commits. Paging is local over the iteration list.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Page<crate::domain::pull_request::Iteration>>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_pull_request_iterations(
        &self,
        params: Parameters<PullRequestParameters<ListPullRequestIterationsParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.list_pull_request_iterations(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "list_pull_request_changes",
        description = "List the changes between an iteration and an earlier one (or the common base with compare_to 0). Each change carries its tracking ID, type, old and new paths, object IDs and folder flag. Paging is local over the change list.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Page<crate::domain::pull_request::Change>>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_pull_request_changes(
        &self,
        params: Parameters<PullRequestParameters<ListPullRequestChangesParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.list_pull_request_changes(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "get_pull_request_diff",
        description = "Render a bounded deterministic UTF-8 unified diff with three context lines for one tracked change in an iteration comparison. Sides are capped at 512 KiB, generated patches at 1 MiB, and LCS work at 2,000,000 cells; binary, non-UTF-8, LFS, submodule, size_limit and work_limit changes return metadata and omission_reason without a patch.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::FileDiff>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn get_pull_request_diff(
        &self,
        params: Parameters<PullRequestParameters<GetPullRequestDiffParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.get_pull_request_diff(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "list_pull_request_reviewers",
        description = "List reviewers assigned to a pull request with their identity, required flag, vote, container flag and group attribution (voted_for). Paging is local over the reviewer list.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Page<crate::domain::pull_request::Reviewer>>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_pull_request_reviewers(
        &self,
        params: Parameters<PullRequestParameters<ListPullRequestReviewersParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.list_pull_request_reviewers(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "add_pull_request_reviewer",
        description = "Assign a reviewer GUID to an active pull request with vote 0 and optional required flag (false by default). Existing compatible assignments are preserved without overwriting votes; incompatible assignments are refused.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Reviewer>>(),
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn add_pull_request_reviewer(
        &self,
        params: Parameters<PullRequestParameters<AddPullRequestReviewerParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.add_pull_request_reviewer(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "remove_pull_request_reviewer",
        description = "Remove an optional reviewer assignment from an active pull request after explicit confirm=true. Policy-required reviewers and entries without a verified required flag are refused before any DELETE.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::ReviewerAck>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn remove_pull_request_reviewer(
        &self,
        params: Parameters<PullRequestParameters<RemovePullRequestReviewerParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.remove_pull_request_reviewer(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "vote_pull_request",
        description = "Cast or clear the authenticated caller's reviewer vote (approve, approve_with_suggestions, reset, wait, reject) on an active pull request after verifying expected_source_commit against the pull request and live source branch.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::VoteReceipt>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn vote_pull_request(
        &self,
        params: Parameters<PullRequestParameters<VotePullRequestParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.vote_pull_request(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "list_pull_request_work_items",
        description = "List WorkItems associated with a pull request via the Git pull request workitems endpoint. Paging is local over the returned list.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Page<crate::domain::pull_request::WorkItemRef>>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn list_pull_request_work_items(
        &self,
        params: Parameters<PullRequestParameters<ListPullRequestWorkItemsParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.list_pull_request_work_items(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "link_pull_request_work_item",
        description = "Add an explicit ArtifactLink (Pull Request) from a same-project WorkItem to a pull request using a revision-guarded JSON Patch. Duplicate explicit links return an unchanged write outcome.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::RelationState>>(),
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn link_pull_request_work_item(
        &self,
        params: Parameters<PullRequestParameters<LinkPullRequestWorkItemParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.link_pull_request_work_item(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "unlink_pull_request_work_item",
        description = "Remove an explicit ArtifactLink (Pull Request) between a same-project WorkItem and a pull request after explicit confirm=true using a revision-guarded JSON Patch. Commit-derived Git associations may remain.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::RelationState>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn unlink_pull_request_work_item(
        &self,
        params: Parameters<PullRequestParameters<UnlinkPullRequestWorkItemParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.unlink_pull_request_work_item(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "get_pull_request_checks",
        description = "Evaluate pull request merge readiness from PR state, live source/target branch heads, PR statuses (excluding stale iterations) and CodeReview policy evaluations, preserving per-source errors.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::Checks>>(),
        annotations(read_only_hint = true, destructive_hint = false, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn get_pull_request_checks(
        &self,
        params: Parameters<PullRequestParameters<GetPullRequestChecksParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.get_pull_request_checks(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "set_pull_request_draft",
        description = "Publish a draft pull request (draft=false) or convert an active pull request back to draft (draft=true). Refuses inactive pull requests and refuses converting to draft while auto-complete is enabled.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::PullRequest>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn set_pull_request_draft(
        &self,
        params: Parameters<PullRequestParameters<SetPullRequestDraftParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.set_pull_request_draft(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "set_pull_request_auto_complete",
        description = "Enable or disable pull request auto-complete after explicit confirm=true and verify the stored setting by readback. Enabling requires caller identity, a published active PR, merge strategy and verified expected_source_commit; when enabled, auto-complete can merge future pushes automatically once policies pass.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::AutoCompleteState>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = true)
    )]
    pub(crate) async fn set_pull_request_auto_complete(
        &self,
        params: Parameters<PullRequestParameters<SetPullRequestAutoCompleteParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.set_pull_request_auto_complete(params)
            })
            .await,
        ))
    }

    #[tool(
        name = "complete_pull_request",
        description = "Complete a published active pull request with auto-complete disabled after explicit confirm=true, clean merge readiness (no_known_blockers), and verified expected_source_commit. Never deletes source branches, transitions WorkItems, bypasses policies, or polls indefinitely; reconcile pending merges with get_pull_request.",
        output_schema = rmcp::handler::server::tool::schema_for_output::<PullRequestToolResult<crate::domain::pull_request::CompletionReceipt>>(),
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = true)
    )]
    pub(crate) async fn complete_pull_request(
        &self,
        params: Parameters<PullRequestParameters<CompletePullRequestParams>>,
    ) -> Result<CallToolResult, String> {
        Ok(pull_request_written_result(
            pull_request_call(params.0.0, |params| {
                self.pull_requests.complete_pull_request(params)
            })
            .await,
        ))
    }
}

#[tool_handler]
impl rmcp::ServerHandler for AdoMcpHandler {
    fn get_info(&self) -> rmcp::model::ServerConfig {
        let capabilities = rmcp::model::ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .enable_skills()
            .build();

        rmcp::model::ServerConfig::new(capabilities)
            .with_server_info(rmcp::model::Implementation::new("ado-mcp", env!("CARGO_PKG_VERSION")))
            .with_instructions(format!(
                "Use get_status for Azure DevOps connectivity and default project. For workflow guidance read {} and only the relevant reference. Verify the target before writes and reconcile uncertain outcomes before retrying.",
                skills::ENTRY
            ))
    }

    async fn list_skills(
        &self,
        request: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListSkillsResult, ErrorData> {
        single_page(request)?;
        Ok(ListSkillsResult::with_all_items(vec![
            skills::guide()?.manifest.clone(),
        ]))
    }

    async fn get_skill(
        &self,
        request: GetSkillRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<GetSkillResult, ErrorData> {
        if request.uri != skills::ENTRY {
            return Err(ErrorData::invalid_params("Unknown skill URI", None));
        }
        Ok(GetSkillResult::new(skills::guide()?.manifest.clone()))
    }

    async fn list_resources(
        &self,
        request: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        single_page(request)?;
        Ok(ListResourcesResult::with_all_items(vec![
            skills::guide()?.resource.clone(),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        skills::guide()?.read(&request.uri).map(Into::into)
    }
}

fn single_page(request: Option<PaginatedRequestParams>) -> Result<(), ErrorData> {
    if request.and_then(|params| params.cursor).is_some() {
        return Err(ErrorData::invalid_params("Unknown cursor", None));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use azure_devops_client::InMemoryAzureClient;
    use std::sync::Arc;

    #[test]
    fn handler_get_info() {
        let h = test_handler();
        let info = rmcp::ServerHandler::get_info(&h);
        assert!(info.instructions.is_some());
        let instructions = info.instructions.unwrap();
        assert!(instructions.contains("Azure DevOps"));
        assert!(instructions.contains(skills::ENTRY));
        assert!(!instructions.contains(&Tool::all_names()));
    }

    /// A dashboard surface that reports "not configured" on every call, so the
    /// work item tests do not depend on the dashboard adapter.
    fn unavailable_dashboards() -> DashboardOperations {
        DashboardOperations::unavailable(DashboardError::new(
            DashboardReason::ConfigurationError,
            "the dashboard surface is not configured in this test",
        ))
    }

    /// A pull request surface that is unavailable in work item tests.
    fn unavailable_pull_requests() -> PullRequestOperations {
        PullRequestOperations::unavailable(PrError::new(
            crate::domain::pull_request::PrReason::ConfigurationError,
            "the pull request surface is not configured in this test",
        ))
    }

    fn test_handler() -> AdoMcpHandler {
        let base = InMemoryAzureClient::default();
        // Seed work items that several link-management tests query by id.
        {
            let mut work_items = base.work_items.lock().unwrap();
            for id in 100..=300 {
                let next = id + 1;
                work_items
                    .entry(id)
                    .or_insert_with(|| azure_devops_client::WorkItem {
                        id,
                        rev: Some(1),
                        fields: serde_json::json!({"System.Title": "seed"}),
                        comments: None,
                        relations: Some(vec![azure_devops_client::Relation {
                            rel: Some("System.LinkTypes.Related".to_string()),
                            url: format!("https://example.com/workItems/{}", next),
                            attributes: None,
                        }]),
                    });
            }
        }
        let client = Arc::new(base);
        AdoMcpHandler::new(
            WorkItemOperations::new(client.clone()),
            LinkOperations::new(client.clone()),
            CommentOperations::new(client.clone()),
            ProjectLookup::new(client.clone()),
            QueryOperations::new(client),
            unavailable_dashboards(),
            unavailable_pull_requests(),
        )
    }

    #[tokio::test]
    async fn handler_basic_get_status() {
        let h = test_handler();
        let res = h
            .get_status(Parameters(GetStatusParams {
                show_secrets: None,
                include_projects: None,
            }))
            .await
            .unwrap();
        assert_eq!(res.0.status, "ok");
        assert_eq!(res.0.project_count, 1);
        assert!(res.0.projects.is_empty());
    }

    #[tokio::test]
    async fn handler_create_work_item() {
        let h = test_handler();
        let params = CreateWorkItemParams {
            project: "Demo".into(),
            wi_type: "Task".into(),
            fields: serde_json::from_value(serde_json::json!({"System.Title":"Test from handler"}))
                .unwrap(),
            relations: None,
            comments: None,
        };
        let res = h.create_work_item(Parameters(params)).await.unwrap();
        assert_eq!(res.0.id, 123);
    }

    #[tokio::test]
    async fn handler_get_work_item_with_comments() {
        let h = test_handler();
        let params = GetWorkItemParams {
            id: Some(WorkItemId::Int(123)),
            fields: None,
            expand: Some("Comments".into()),
            include_comments: None,
            include_description: None,
            relations_format: None,
        };
        let res = h.get_work_item(Parameters(params)).await.unwrap();
        assert_eq!(res.0.id, 123);
        assert!(res.0.comments.is_some());
        let comments = res.0.comments.unwrap();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].text, "hello");
    }

    #[tokio::test]
    async fn handler_get_work_item_with_include_comments_flag() {
        let h = test_handler();
        let params = GetWorkItemParams {
            id: Some(WorkItemId::Int(123)),
            fields: None,
            expand: None,
            include_comments: Some(true),
            include_description: None,
            relations_format: None,
        };
        let res = h.get_work_item(Parameters(params)).await.unwrap();
        assert_eq!(res.0.id, 123);
        assert!(res.0.comments.is_some());
        let comments = res.0.comments.unwrap();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].text, "hello");
    }

    #[test]
    fn deser_get_work_item_params_accepts_int_and_string() {
        let json_int = r#"{ "id": 123 }"#;
        let p_int: GetWorkItemParams = serde_json::from_str(json_int).expect("deserialize int");
        match p_int.id {
            Some(WorkItemId::Int(i)) => assert_eq!(i, 123),
            _ => panic!("expected int variant"),
        }

        let json_str = r#"{ "id": "123" }"#;
        let p_str: GetWorkItemParams = serde_json::from_str(json_str).expect("deserialize str");
        match p_str.id {
            Some(WorkItemId::Str(s)) => assert_eq!(s, "123"),
            _ => panic!("expected str variant"),
        }

        let json_missing = r#"{ }"#;
        let res: Result<GetWorkItemParams, _> = serde_json::from_str(json_missing);
        assert!(res.is_ok());
        let p_missing = res.expect("parse missing");
        assert!(p_missing.id.is_none());
    }

    #[tokio::test]
    async fn handler_get_work_item_with_string_id() {
        let h = test_handler();
        let params = GetWorkItemParams {
            id: Some(WorkItemId::Str("9349327".into())),
            fields: None,
            expand: None,
            include_comments: None,
            include_description: None,
            relations_format: None,
        };
        let res = h.get_work_item(Parameters(params)).await.unwrap();
        assert_eq!(res.0.id, 9349327);
    }

    #[tokio::test]
    async fn handler_get_workitem_comments() {
        let h = test_handler();
        let params = GetWorkitemCommentsParams {
            id: WorkItemId::Int(123),
        };
        let res = h.get_workitem_comments(Parameters(params)).await.unwrap();
        assert_eq!(res.0.id, 123);
        assert_eq!(res.0.total, 1);
        assert_eq!(res.0.comments[0].text, "hello");
    }

    #[tokio::test]
    async fn manage_work_item_link_add_removes() {
        let h = test_handler();

        let params = ManageWorkItemLinkParams {
            action: "add".to_string(),
            source_id: WorkItemId::Int(100),
            target: WorkItemId::Int(101),
            link_type: Some("System.LinkTypes.Related".to_string()),
            attributes: None,
        };
        let res = h.manage_work_item_link(Parameters(params)).await.unwrap();
        assert!(res.0.success);
        assert!(res.0.relations.is_some());
        let rels = res.0.relations.unwrap();
        assert!(rels.iter().any(|r| r.url.ends_with("/101")));

        let params2 = ManageWorkItemLinkParams {
            action: "remove".to_string(),
            source_id: WorkItemId::Int(100),
            target: WorkItemId::Int(101),
            link_type: None,
            attributes: None,
        };
        let res2 = h.manage_work_item_link(Parameters(params2)).await.unwrap();
        assert!(res2.0.success);
    }

    #[tokio::test]
    async fn update_work_item_azure_missing_fields_error_is_wrapped() {
        use crate::test_helpers::missing_fields_client;
        let bad = missing_fields_client();
        let h = AdoMcpHandler::new(
            WorkItemOperations::new(bad.clone()),
            LinkOperations::new(bad.clone()),
            CommentOperations::new(bad.clone()),
            ProjectLookup::new(bad.clone()),
            QueryOperations::new(bad),
            unavailable_dashboards(),
            unavailable_pull_requests(),
        );
        let params = UpdateWorkItemParams {
            id: WorkItemId::Int(999),
            patch: Some(serde_json::json!([
                {"op":"add","path":"/relations/-","value":{"rel":"System.LinkTypes.Related","url":"https://example.com/workItems/1"}}
            ])),
            tags: None,
            expected_rev: None,
        };
        let res = h.update_work_item(Parameters(params)).await;
        assert!(res.is_err());
        let err = res.err().unwrap().to_string();
        assert!(err.contains("missing field `fields`"));
        assert!(err.contains("To add a relation to an existing work item"));
    }

    #[tokio::test]
    async fn handler_add_comment() {
        let h = test_handler();
        let params = AddCommentParams {
            id: WorkItemId::Int(123),
            text: "handler test comment".into(),
        };
        let res = h.add_comment(Parameters(params)).await.unwrap();
        assert_eq!(res.0.id, 123);
        assert_eq!(res.0.text, "handler test comment");
    }

    #[tokio::test]
    async fn manage_work_item_link_various_types() {
        let h = test_handler();

        let rel_types = [
            "System.LinkTypes.Related",
            "System.LinkTypes.Hierarchy-Forward",
            "System.LinkTypes.Hierarchy-Reverse",
            "System.LinkTypes.Dependency-Forward",
            "System.LinkTypes.Dependency-Reverse",
            "Microsoft.VSTS.Common.Implementation",
        ];

        for rel in rel_types.iter() {
            let params = ManageWorkItemLinkParams {
                action: "add".to_string(),
                source_id: WorkItemId::Int(200),
                target: WorkItemId::Int(201),
                link_type: Some(rel.to_string()),
                attributes: None,
            };
            let res = h.manage_work_item_link(Parameters(params)).await.unwrap();
            assert!(res.0.success, "add failed for rel {}", rel);
            let rels = res.0.relations.unwrap_or_default();
            assert!(
                rels.iter()
                    .any(|r| r.rel == *rel && r.url.ends_with("/201")),
                "relation with rel {} not found",
                rel
            );
        }

        let params2 = ManageWorkItemLinkParams {
            action: "remove".to_string(),
            source_id: WorkItemId::Int(200),
            target: WorkItemId::Int(201),
            link_type: None,
            attributes: None,
        };
        let res2 = h.manage_work_item_link(Parameters(params2)).await.unwrap();
        assert!(res2.0.success);
    }

    #[test]
    fn manage_work_item_link_deserialize_hints_on_misnamed_keys() {
        let bad = serde_json::json!({
            "action": "add",
            "relationType": "KL.CommonImplementationInfo-Forward",
            "sourceWorkItemId": 100,
            "targetWorkItemId": 200
        });

        let res: Result<ManageWorkItemLinkParams, _> = serde_json::from_value(bad);
        assert!(res.is_err());
        let err = res.err().unwrap().to_string();
        assert!(err.contains("missing required fields"));
        assert!(err.contains("use `link_type`"));
        assert!(err.contains("use `source_id`"));
    }

    #[test]
    fn manage_work_item_link_detects_relationtype_with_valid_keys() {
        let bad = serde_json::json!({
            "action": "add",
            "source_id": 100,
            "target": 200,
            "relationType": "KL.CommonImplementationInfo-Forward",
            "comment": "Linked from SIEM roadmap CSV import (automation)"
        });

        let res: Result<ManageWorkItemLinkParams, _> = serde_json::from_value(bad);
        assert!(res.is_err());
        let err = res.err().unwrap().to_string();
        assert!(err.contains("use `link_type`"));
    }

    #[test]
    fn manage_work_item_link_accepts_comment_shorthand() {
        let payload = serde_json::json!({
            "action": "add",
            "source_id": 100,
            "target": 200,
            "link_type": "KL.CommonImplementationInfo-Forward",
            "comment": "Linked from SIEM roadmap CSV import"
        });
        let res: ManageWorkItemLinkParams = serde_json::from_value(payload).unwrap();
        assert!(res.attributes.is_some());
        let attrs = res.attributes.unwrap();
        assert!(attrs.get("comment").is_some());
        assert_eq!(
            attrs.get("comment").unwrap(),
            &serde_json::json!("Linked from SIEM roadmap CSV import")
        );
    }

    #[test]
    fn manage_work_item_link_rejects_fields_key() {
        let payload = serde_json::json!({
            "action": "add",
            "source_id": 100,
            "target": 200,
            "link_type": "KL.CommonImplementationInfo-Forward",
            "fields": {}
        });
        let res: Result<ManageWorkItemLinkParams, _> = serde_json::from_value(payload);
        assert!(res.is_err());
        let err = res.err().unwrap().to_string();
        assert!(err.contains("found top-level"));
        assert!(err.contains("update_work_item"));
    }

    #[tokio::test]
    async fn manage_work_item_link_url_and_external_types() {
        let h = test_handler();

        let remote_url = "https://dev.azure.com/otherorg/_apis/wit/workItems/350".to_string();
        let params = ManageWorkItemLinkParams {
            action: "add".to_string(),
            source_id: WorkItemId::Int(300),
            target: WorkItemId::Str(remote_url.clone()),
            link_type: Some("System.LinkTypes.Remote.Related".to_string()),
            attributes: None,
        };
        let res = h.manage_work_item_link(Parameters(params)).await.unwrap();
        assert!(res.0.success);
        let rels = res.0.relations.unwrap_or_default();
        assert!(
            rels.iter()
                .any(|r| r.rel == "System.LinkTypes.Remote.Related" && r.url == remote_url)
        );

        let bad_target =
            "https://tfs.example.com/tfs/DefaultCollection/_workitems/edit/9999999".to_string();
        let bad_params = ManageWorkItemLinkParams {
            action: "add".to_string(),
            source_id: WorkItemId::Int(302),
            target: WorkItemId::Str(bad_target),
            link_type: Some("System.LinkTypes.Remote.Related".to_string()),
            attributes: None,
        };
        let bad_res = h.manage_work_item_link(Parameters(bad_params)).await;
        assert!(bad_res.is_err());
        let bad_err = bad_res.err().unwrap();
        assert!(bad_err.contains("suspicious target URL"));

        let web_url = "https://example.com/docs/guide".to_string();
        let params2 = ManageWorkItemLinkParams {
            action: "add".to_string(),
            source_id: WorkItemId::Int(301),
            target: WorkItemId::Str(web_url.clone()),
            link_type: Some("Hyperlink".to_string()),
            attributes: None,
        };
        let res2 = h.manage_work_item_link(Parameters(params2)).await.unwrap();
        assert!(res2.0.success);
        let rels2 = res2.0.relations.unwrap_or_default();
        assert!(
            rels2
                .iter()
                .any(|r| r.rel == "Hyperlink" && r.url == web_url)
        );
    }

    #[tokio::test]
    async fn manage_work_item_link_wraps_azure_missing_fields_error() {
        use crate::test_helpers::missing_fields_client;
        let bad = missing_fields_client();
        let h = AdoMcpHandler::new(
            WorkItemOperations::new(bad.clone()),
            LinkOperations::new(bad.clone()),
            CommentOperations::new(bad.clone()),
            ProjectLookup::new(bad.clone()),
            QueryOperations::new(bad),
            unavailable_dashboards(),
            unavailable_pull_requests(),
        );
        let params = ManageWorkItemLinkParams {
            action: "add".to_string(),
            source_id: WorkItemId::Int(400),
            target: WorkItemId::Int(401),
            link_type: Some("System.LinkTypes.Related".to_string()),
            attributes: None,
        };

        let res = h.manage_work_item_link(Parameters(params)).await;
        assert!(res.is_err());
        let err = res.err().unwrap();
        assert!(err.contains("missing field `fields`"));
        assert!(err.contains("To add a relation to an existing work item"));
    }

    #[tokio::test]
    async fn update_work_item_tags_read_and_modify() {
        let h = test_handler();

        let add_patch = serde_json::json!([
            {"op":"add","path":"/fields/System.Tags","value":"urgent;ops"}
        ]);
        let params = UpdateWorkItemParams {
            id: WorkItemId::Int(400),
            patch: Some(add_patch),
            tags: None,
            expected_rev: None,
        };
        let res = h.update_work_item(Parameters(params)).await.unwrap();
        let tags_val = res
            .0
            .fields
            .extra
            .as_ref()
            .and_then(|m| m.get("System.Tags"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert_eq!(tags_val, "urgent;ops");

        let remove_patch = serde_json::json!([
            {"op":"remove","path":"/fields/System.Tags"}
        ]);
        let params2 = UpdateWorkItemParams {
            id: WorkItemId::Int(400),
            patch: Some(remove_patch),
            tags: None,
            expected_rev: None,
        };
        let res2 = h.update_work_item(Parameters(params2)).await.unwrap();
        let tags_val2 = res2
            .0
            .fields
            .extra
            .as_ref()
            .and_then(|m| m.get("System.Tags"))
            .and_then(|v| v.as_str());
        assert!(tags_val2.is_none());
    }

    #[tokio::test]
    async fn create_and_manage_custom_date_fields() {
        let h = test_handler();

        let mut extra_map = std::collections::BTreeMap::new();
        extra_map.insert(
            "Custom.EstimationExpectedDate".to_string(),
            serde_json::Value::String("2026-03-01".to_string()),
        );
        let params = CreateWorkItemParams {
            project: "Demo".into(),
            wi_type: "Task".into(),
            fields: WorkItemFields {
                title: Some("Estimate due date".into()),
                description: None,
                extra: Some(extra_map),
            },
            relations: None,
            comments: None,
        };
        let res = h.create_work_item(Parameters(params)).await.unwrap();
        let est = res
            .0
            .fields
            .extra
            .as_ref()
            .and_then(|m| m.get("Custom.EstimationExpectedDate"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert_eq!(est, "2026-03-01");

        let update_patch = serde_json::json!([
            {"op":"replace","path":"/fields/Custom.EstimationExpectedDate","value":"2026-03-15"}
        ]);
        let up_params = UpdateWorkItemParams {
            id: WorkItemId::Int(123),
            patch: Some(update_patch),
            tags: None,
            expected_rev: None,
        };
        let res2 = h.update_work_item(Parameters(up_params)).await.unwrap();
        let est2 = res2
            .0
            .fields
            .extra
            .as_ref()
            .and_then(|m| m.get("Custom.EstimationExpectedDate"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert_eq!(est2, "2026-03-15");

        let remove_patch = serde_json::json!([
            {"op":"remove","path":"/fields/Custom.EstimationExpectedDate"}
        ]);
        let rm_params = UpdateWorkItemParams {
            id: WorkItemId::Int(123),
            patch: Some(remove_patch),
            tags: None,
            expected_rev: None,
        };
        let res3 = h.update_work_item(Parameters(rm_params)).await.unwrap();
        let est3 = res3
            .0
            .fields
            .extra
            .as_ref()
            .and_then(|m| m.get("Custom.EstimationExpectedDate"))
            .and_then(|v| v.as_str());
        assert!(est3.is_none());
    }

    /// The dashboard tools publish their failures as tool results, not as
    /// protocol errors: the caller gets the same envelope, the same reason
    /// token and the same text content as a successful call.
    #[tokio::test]
    async fn dashboard_tools_report_a_structured_refusal() {
        let h = test_handler();
        let result = h
            .list_teams(Parameters(DashboardParameters(Ok(ListTeamsParams {
                project: "Demo".into(),
                offset: None,
                limit: None,
            }))))
            .await
            .expect("a domain refusal is not a protocol error");
        assert_eq!(result.is_error, Some(true), "domain refusals set isError");
        let structured = result.structured_content.expect("structured content");
        assert_eq!(structured["ok"], false);
        assert_eq!(structured["reason"], "configuration_error");
        assert!(structured["hint"].is_string());
        assert!(
            structured.get("data").is_none(),
            "a refusal carries no data: {structured}"
        );
        let text = result
            .content
            .first()
            .and_then(|block| block.as_text())
            .map(|text| text.text.clone())
            .expect("text content");
        let parsed: serde_json::Value = serde_json::from_str(&text).expect("text is JSON");
        assert_eq!(parsed, structured, "text and structured content agree");
    }
}
