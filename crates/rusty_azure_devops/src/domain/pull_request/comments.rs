//! Comment moderation DTOs: `reply_pull_request_comment`,
//! `update_pull_request_comment` and `delete_pull_request_comment`.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{NonNullableSchema, PrError};

/// Parameters of `reply_pull_request_comment`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ReplyPullRequestCommentParams {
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
    /// Comment ID inside the thread that this reply answers.
    #[schemars(range(min = 1, max = 2147483647))]
    pub parent_comment_id: u32,
    /// Reply as literal Markdown, 1 to 10000 characters.
    #[schemars(length(min = 1, max = 10000))]
    pub content: String,
}

/// Parameters of `update_pull_request_comment`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdatePullRequestCommentParams {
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
    /// Comment ID inside the thread.
    #[schemars(range(min = 1, max = 2147483647))]
    pub comment_id: u32,
    /// New comment text as literal Markdown, 1 to 10000 characters.
    #[schemars(length(min = 1, max = 10000))]
    pub content: String,
}

/// Parameters of `delete_pull_request_comment`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct DeletePullRequestCommentParams {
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
    /// Comment ID inside the thread.
    #[schemars(range(min = 1, max = 2147483647))]
    pub comment_id: u32,
    /// Must be `true`. A deleted comment may leave a tombstone.
    #[schemars(with = "NonNullableSchema<bool>")]
    pub confirm: Option<bool>,
}

/// Acknowledgement of a deleted review comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CommentAck {
    pub thread_id: u32,
    pub comment_id: u32,
    /// `true` when Azure DevOps accepted the deletion.
    pub deleted: bool,
    /// `true` when the comment or thread remains as a tombstone, `false` when
    /// it was removed entirely; absent when the readback could not confirm it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tombstone_retained: Option<bool>,
}

/// Validate a review comment ID.
pub(crate) fn validated_comment_id(value: u32) -> Result<u32, PrError> {
    if value == 0 {
        return Err(PrError::invalid_input("comment_id", "must be positive"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_ids_are_positive() {
        assert!(validated_comment_id(1).is_ok());
        assert!(validated_comment_id(0).is_err());
    }
}
