//! Reviewer assignment DTOs: listing, adding and removing reviewers.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{NonNullableSchema, PullRequestIdentity};

/// A reviewer assigned to a pull request, including group attribution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Reviewer {
    pub identity: PullRequestIdentity,
    /// Recorded vote: 10, 5, 0, -5 or -10.
    pub vote: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_required: Option<bool>,
    /// `true` when the reviewer is a group or container.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_container: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_declined: Option<bool>,
    /// Groups or teams on whose behalf this reviewer voted or is attributed.
    pub voted_for: Vec<PullRequestIdentity>,
}

/// Acknowledgement of a removed reviewer assignment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ReviewerAck {
    pub pull_request_id: u32,
    pub reviewer_id: String,
    pub removed: bool,
}

/// Parameters of `list_pull_request_reviewers`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListPullRequestReviewersParams {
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

/// Parameters of `add_pull_request_reviewer`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct AddPullRequestReviewerParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Reviewer identity GUID in 8-4-4-4-12 form.
    #[schemars(length(min = 36, max = 36))]
    pub reviewer_id: String,
    /// Whether the reviewer is required (`false` by default).
    #[schemars(with = "NonNullableSchema<bool>")]
    pub required: Option<bool>,
}

/// Parameters of `remove_pull_request_reviewer`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct RemovePullRequestReviewerParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Reviewer identity GUID in 8-4-4-4-12 form.
    #[schemars(length(min = 36, max = 36))]
    pub reviewer_id: String,
    /// Must be `true` to confirm removing the reviewer.
    #[schemars(with = "NonNullableSchema<bool>")]
    pub confirm: Option<bool>,
}
