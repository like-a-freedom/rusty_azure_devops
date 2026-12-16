//! WorkItem artifact link DTOs for pull requests.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{NonNullableSchema, PrError};

/// A WorkItem associated with a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WorkItemRef {
    pub id: u32,
    pub url: String,
}

/// Explicit artifact link and Git association state for a WorkItem and PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RelationState {
    pub work_item_id: u32,
    pub rev: u32,
    /// Whether an explicit `ArtifactLink` ("Pull Request") connects the
    /// WorkItem to this pull request after the operation.
    pub explicit_relation_present: bool,
    /// Whether the pull request's Git work-item associations still include
    /// this WorkItem (commit-derived associations can remain after unlink).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_associated: Option<bool>,
}

/// Parameters of `list_pull_request_work_items`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListPullRequestWorkItemsParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Page size, 50 by default, at most 100.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 1, max = 100))]
    pub limit: Option<u32>,
    /// Opaque continuation cursor from a previous page.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 2048))]
    pub cursor: Option<String>,
}

/// Parameters of `link_pull_request_work_item`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct LinkPullRequestWorkItemParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Same-project WorkItem ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub work_item_id: u32,
}

/// Parameters of `unlink_pull_request_work_item`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct UnlinkPullRequestWorkItemParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Same-project WorkItem ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub work_item_id: u32,
    /// Must be `true` to confirm removing the explicit pull request link.
    #[schemars(with = "NonNullableSchema<bool>")]
    pub confirm: Option<bool>,
}

/// Validate a positive 32-bit WorkItem ID.
pub(crate) fn validated_work_item_id(id: u32) -> Result<i32, PrError> {
    if id == 0 {
        return Err(PrError::invalid_input("work_item_id", "must be positive"));
    }
    i32::try_from(id).map_err(|_| {
        PrError::invalid_input("work_item_id", "must be within 32-bit signed integer range")
    })
}
