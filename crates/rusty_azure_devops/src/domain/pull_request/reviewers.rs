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

/// Reviewer vote options in design order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PullRequestVote {
    Approve,
    ApproveWithSuggestions,
    Reset,
    Wait,
    Reject,
}

impl PullRequestVote {
    /// Numeric Azure DevOps vote value.
    pub fn as_i64(self) -> i64 {
        match self {
            Self::Approve => 10,
            Self::ApproveWithSuggestions => 5,
            Self::Reset => 0,
            Self::Wait => -5,
            Self::Reject => -10,
        }
    }
}

/// Recorded vote receipt for the authenticated caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VoteReceipt {
    pub pull_request_id: u32,
    pub reviewer: Reviewer,
    pub expected_source_commit: String,
    pub observed_source_commit: String,
    pub head_changed_after_vote: bool,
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

/// Parameters of `vote_pull_request`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VotePullRequestParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Caller vote to record on the pull request.
    pub vote: PullRequestVote,
    /// Expected 40-character hexadecimal SHA-1 commit ID of the source head.
    #[schemars(length(min = 40, max = 40), regex(pattern = "^[0-9a-fA-F]{40}$"))]
    pub expected_source_commit: String,
}
