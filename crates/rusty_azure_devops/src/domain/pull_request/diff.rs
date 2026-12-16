//! Diff DTOs for rendering bounded unified diffs of pull request changes.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::NonNullableSchema;

/// A bounded unified diff for one pull request change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FileDiff {
    pub change_tracking_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_path: Option<String>,
    pub old_commit_id: String,
    pub new_commit_id: String,
    pub iteration: u32,
    pub compare_to: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unified_diff: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub omission_reason: Option<String>,
}

/// Parameters of `get_pull_request_diff`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct GetPullRequestDiffParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Iteration to inspect, at least 1.
    #[schemars(range(min = 1, max = 2147483647))]
    pub iteration: u32,
    /// Earlier iteration to compare against, or 0 for the common base.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 0, max = 2147483647))]
    pub compare_to: Option<u32>,
    /// Change tracking ID from `list_pull_request_changes`.
    #[schemars(range(min = 1, max = 2147483647))]
    pub change_tracking_id: u32,
}
