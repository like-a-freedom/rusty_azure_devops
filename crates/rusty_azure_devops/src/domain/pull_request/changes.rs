//! Revision DTOs: commits, iterations and iteration changes.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{NonNullableSchema, PrError};

/// A Git author or committer attached to a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CommitIdentity {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

/// One commit in a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Commit {
    pub commit_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<CommitIdentity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committer: Option<CommitIdentity>,
    /// The complete commit message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// The first line of the commit message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// One iteration of a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Iteration {
    pub id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_commit_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_commit_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub common_commit_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One change between two iterations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Change {
    pub change_tracking_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_object_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_object_id: Option<String>,
    pub is_folder: bool,
}

/// Parameters of `list_pull_request_commits`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListPullRequestCommitsParams {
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

/// Parameters of `list_pull_request_iterations`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListPullRequestIterationsParams {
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

/// Parameters of `list_pull_request_changes`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListPullRequestChangesParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
    /// Iteration to compare, at least 1.
    #[schemars(range(min = 1, max = 2147483647))]
    pub iteration: u32,
    /// Earlier iteration to compare against, or 0 for the common base.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 0, max = 2147483647))]
    pub compare_to: Option<u32>,
    /// Page size, 50 by default, at most 100.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 1, max = 100))]
    pub limit: Option<u32>,
    /// Opaque continuation cursor from a previous page.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 2048))]
    pub cursor: Option<String>,
}

/// Validate an iteration number.
pub(crate) fn validated_iteration(value: u32) -> Result<u32, PrError> {
    if value == 0 {
        return Err(PrError::invalid_input("iteration", "must be positive"));
    }
    Ok(value)
}

/// Validate a comparison base: 0 is the common base, otherwise an earlier
/// iteration than `iteration`.
pub(crate) fn validated_compare_to(value: u32, iteration: u32) -> Result<u32, PrError> {
    if value >= iteration {
        return Err(PrError::invalid_input(
            "compare_to",
            "must be 0 or an earlier iteration than iteration",
        ));
    }
    Ok(value)
}

/// Validate a change tracking ID.
pub(crate) fn validated_tracking_id(value: u32) -> Result<u32, PrError> {
    if value == 0 {
        return Err(PrError::invalid_input(
            "change_tracking_id",
            "must be positive",
        ));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_must_be_earlier() {
        assert_eq!(validated_compare_to(0, 3).unwrap(), 0);
        assert_eq!(validated_compare_to(2, 3).unwrap(), 2);
        assert!(validated_compare_to(3, 3).is_err());
        assert!(validated_iteration(0).is_err());
        assert!(validated_tracking_id(0).is_err());
    }
}
