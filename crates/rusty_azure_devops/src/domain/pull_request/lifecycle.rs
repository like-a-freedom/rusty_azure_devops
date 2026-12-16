//! Lifecycle DTOs: `abandon_pull_request`, `reactivate_pull_request`,
//! `set_pull_request_draft` and `set_pull_request_auto_complete`.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{NonNullableSchema, PullRequest, PullRequestCompletionOptions, PullRequestIdentity};

/// Parameters of `abandon_pull_request`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct AbandonPullRequestParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    pub pull_request_id: u32,
    /// Must be `true`. An abandoned pull request is kept, never deleted.
    #[schemars(with = "NonNullableSchema<bool>")]
    pub confirm: Option<bool>,
}

/// Parameters of `reactivate_pull_request`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ReactivatePullRequestParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    pub pull_request_id: u32,
}

/// Merge strategy applied when completing or auto-completing a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum MergeStrategy {
    NoFastForward,
    Squash,
    Rebase,
    RebaseMerge,
}

impl MergeStrategy {
    /// Wire value sent in `completionOptions.mergeStrategy`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoFastForward => "noFastForward",
            Self::Squash => "squash",
            Self::Rebase => "rebase",
            Self::RebaseMerge => "rebaseMerge",
        }
    }
}

/// Parameters of `set_pull_request_draft`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct SetPullRequestDraftParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// `false` publishes a draft pull request; `true` converts an active PR back to draft.
    pub draft: bool,
}

/// Parameters of `set_pull_request_auto_complete`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct SetPullRequestAutoCompleteParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// `true` enables auto-complete for the authenticated caller; `false` disables it.
    pub enabled: bool,
    /// Merge strategy; required when `enabled=true`, rejected when `enabled=false`.
    #[schemars(with = "NonNullableSchema<MergeStrategy>")]
    pub strategy: Option<MergeStrategy>,
    /// Expected 40-character hexadecimal SHA-1 commit ID of the source head;
    /// required when `enabled=true`, rejected when `enabled=false`.
    #[schemars(
        with = "NonNullableSchema<String>",
        length(min = 40, max = 40),
        regex(pattern = "^[0-9a-fA-F]{40}$")
    )]
    pub expected_source_commit: Option<String>,
    /// Must be `true` to confirm enabling or disabling auto-complete.
    #[schemars(with = "NonNullableSchema<bool>")]
    pub confirm: Option<bool>,
}

/// Verified effective auto-complete setting alongside the read-back pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AutoCompleteState {
    pub pull_request_id: u32,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_complete_set_by: Option<PullRequestIdentity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_options: Option<PullRequestCompletionOptions>,
    /// Warning emitted when auto-complete is enabled that future pushes can merge automatically.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub future_push_note: Option<String>,
    pub pull_request: PullRequest,
}
