//! Discussion DTOs: `list_pull_request_threads`, `get_pull_request_thread`
//! and `create_pull_request_thread`.
//!
//! Threads preserve unknown upstream statuses on reads. Deleted comments keep
//! their identity and parent link as tombstones but never expose their content.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{NonNullableSchema, PrError, PullRequestIdentity};

/// Longest comment this surface accepts, in characters.
pub const MAX_COMMENT_CHARS: usize = 10_000;

/// Status filter for `list_pull_request_threads`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ThreadStatus {
    #[default]
    Active,
    Fixed,
    WontFix,
    Closed,
    ByDesign,
    Pending,
}

impl ThreadStatus {
    /// The status token as Azure DevOps reports it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Fixed => "fixed",
            Self::WontFix => "wontFix",
            Self::Closed => "closed",
            Self::ByDesign => "byDesign",
            Self::Pending => "pending",
        }
    }
}

/// A line and offset inside a thread anchor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ThreadPosition {
    pub line: i64,
    pub offset: i64,
}

/// A code anchor attached to an inline thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ThreadContext {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_file_start: Option<ThreadPosition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_file_end: Option<ThreadPosition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_file_start: Option<ThreadPosition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_file_end: Option<ThreadPosition>,
}

/// One comment inside a review thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ReviewComment {
    pub id: u32,
    /// `0` for a thread root, otherwise the comment it answers.
    pub parent_comment_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<PullRequestIdentity>,
    /// The text, or absent for a deleted comment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// `text`, `system` or `codeChange`, as reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_updated_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_content_updated_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_deleted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted_date: Option<String>,
}

/// A review thread with its comments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Thread {
    pub id: u32,
    /// Upstream status; unknown values are preserved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    pub comments: Vec<ReviewComment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_context: Option<ThreadContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_updated_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_deleted: Option<bool>,
}

/// Parameters of `list_pull_request_threads`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListPullRequestThreadsParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Keep only threads in this status; omit to return every status.
    #[schemars(with = "NonNullableSchema<ThreadStatus>")]
    pub status: Option<ThreadStatus>,
    /// Include fully deleted threads. `false` by default.
    #[schemars(with = "NonNullableSchema<bool>")]
    pub include_deleted: Option<bool>,
    /// Page size, 50 by default, at most 100. Paging is local over the
    /// filtered thread list.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 1, max = 100))]
    pub limit: Option<u32>,
    /// Opaque continuation cursor from a previous page.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 2048))]
    pub cursor: Option<String>,
}

/// Parameters of `get_pull_request_thread`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct GetPullRequestThreadParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Thread ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub thread_id: u32,
}

/// Parameters of `create_pull_request_thread`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct CreatePullRequestThreadParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Root comment as literal Markdown, 1 to 10000 characters.
    #[schemars(length(min = 1, max = 10000))]
    pub content: String,
}

/// Parameters of `update_pull_request_thread`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdatePullRequestThreadParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Thread ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub thread_id: u32,
    /// New thread status.
    pub status: ThreadStatus,
}

/// Validate a review thread ID.
pub(crate) fn validated_thread_id(value: u32) -> Result<u32, PrError> {
    if value == 0 {
        return Err(PrError::invalid_input("thread_id", "must be positive"));
    }
    Ok(value)
}

/// Validate the root comment of a new thread.
pub(crate) fn validated_comment_content(value: &str) -> Result<String, PrError> {
    if value.trim().is_empty() {
        return Err(PrError::invalid_input("content", "must not be blank"));
    }
    if value.chars().count() > MAX_COMMENT_CHARS {
        return Err(PrError::invalid_input(
            "content",
            format!("must be at most {MAX_COMMENT_CHARS} characters"),
        ));
    }
    if value
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(PrError::invalid_input(
            "content",
            "must not contain control characters other than line breaks and tabs",
        ));
    }
    Ok(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_content_is_bounded_and_keeps_markdown() {
        assert!(validated_comment_content("Looks good\n").is_ok());
        assert!(validated_comment_content("   ").is_err());
        assert!(validated_comment_content("a\u{0}b").is_err());
        assert!(validated_comment_content(&"é".repeat(10_000)).is_ok());
        assert!(validated_comment_content(&"é".repeat(10_001)).is_err());
    }

    #[test]
    fn thread_status_tokens_match_upstream() {
        assert_eq!(ThreadStatus::WontFix.as_str(), "wontFix");
        assert_eq!(ThreadStatus::ByDesign.as_str(), "byDesign");
        assert_eq!(
            validated_thread_id(0).unwrap_err().reason,
            crate::domain::pull_request::PrReason::InvalidInput
        );
    }
}
