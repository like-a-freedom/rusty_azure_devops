//! MCP contract for the original WorkItem, project, query and comment tools.
//! Successful calls keep their existing unwrapped JSON payload.

use crate::operations::CreateWorkItemError;
use azure_devops_client::{AzureError, HttpError};
use rmcp::{ErrorData, Json, handler::server::tool::IntoCallToolResult, model::CallToolResponse};
use schemars::JsonSchema;
use serde::Serialize;

/// Published response alternatives. MCP also flags the failure with `isError`.
#[derive(Serialize, JsonSchema)]
#[serde(untagged)]
#[schemars(extend("type" = "object"))]
pub enum WorkItemToolResult<T> {
    Success(T),
    Failure(WorkItemFailure),
}

/// A tool execution failure that clients can act on without parsing prose.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WorkItemFailure {
    #[schemars(extend("const" = false))]
    ok: bool,
    reason: Reason,
    /// Present when creation succeeded but a follow-up comment failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    work_item_id: Option<i64>,
    pub(super) detail: String,
    hint: &'static str,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Reason {
    InvalidInput,
    CommentUnconfirmed,
    RevisionConflict,
    WriteOutcomeUnknown,
    NotFound,
    ConfigurationError,
    UnsupportedOperation,
    UpstreamUnavailable,
    OperationFailed,
}

impl WorkItemFailure {
    fn new(reason: Reason, detail: impl Into<String>, hint: &'static str) -> Self {
        Self {
            ok: false,
            work_item_id: None,
            reason,
            detail: detail.into(),
            hint,
        }
    }

    pub(super) fn invalid_arguments(detail: impl Into<String>) -> Self {
        Self::new(
            Reason::InvalidInput,
            detail,
            "Check the tool's inputSchema and correct the arguments.",
        )
    }
}

impl From<CreateWorkItemError> for WorkItemFailure {
    fn from(error: CreateWorkItemError) -> Self {
        match error {
            CreateWorkItemError::Create(source) => source.into(),
            CreateWorkItemError::Comment { work_item_id, .. } => Self {
                work_item_id: Some(work_item_id),
                ..Self::new(
                    Reason::CommentUnconfirmed,
                    error.to_string(),
                    "Use get_workitem_comments and check System.History. Post only missing comments.",
                )
            },
        }
    }
}

impl From<AzureError> for WorkItemFailure {
    fn from(error: AzureError) -> Self {
        use AzureError::{Config, Http, NotImplemented};
        match error {
            Http(HttpError::Rejected) => Self::invalid_arguments(HttpError::Rejected.to_string()),
            Http(HttpError::Conflict) => Self::new(
                Reason::RevisionConflict,
                "The WorkItem revision changed.",
                "Read the WorkItem again and re-evaluate the change against its current revision.",
            ),
            Http(HttpError::WriteOutcomeUnknown) => Self::new(
                Reason::WriteOutcomeUnknown,
                "The write outcome is unknown.",
                "Search for a creation or read the target and discussion before retrying.",
            ),
            Http(HttpError::NotFound) => Self::new(
                Reason::NotFound,
                "Azure DevOps could not find the target.",
                "Check the project, ID and permissions.",
            ),
            Config(_) => Self::new(
                Reason::ConfigurationError,
                "Azure DevOps configuration is incomplete.",
                "Verify the configured endpoint and project.",
            ),
            NotImplemented | Http(HttpError::UnsupportedRoute) => Self::new(
                Reason::UnsupportedOperation,
                "This operation is unavailable.",
                "Check support for this operation on the configured server.",
            ),
            Http(HttpError::Transport(_) | HttpError::Timeout(_) | HttpError::Fallback { .. }) => {
                Self::new(
                    Reason::UpstreamUnavailable,
                    "Azure DevOps could not complete the request.",
                    "Check connectivity and permissions. Verify any write before retrying.",
                )
            }
            Http(HttpError::Decode(detail)) => Self::new(
                Reason::OperationFailed,
                detail,
                "Check the arguments and verify the target before retrying.",
            ),
        }
    }
}

impl IntoCallToolResult for WorkItemFailure {
    fn into_call_tool_result(self) -> Result<CallToolResponse, ErrorData> {
        Json(self).into_call_tool_result()
    }
}
