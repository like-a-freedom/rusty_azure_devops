//! Search and inspection DTOs: `list_pull_requests` and `get_pull_request`.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{NonNullableSchema, PrError, PrReason};

/// Largest pull request ID Azure DevOps issues (a signed 32-bit integer).
pub const MAX_PULL_REQUEST_ID: u32 = 2_147_483_647;

/// Longest description preview a list item carries, in characters.
pub const DESCRIPTION_PREVIEW_CHARS: usize = 400;

/// Longest branch ref this surface accepts.
pub const MAX_REF_CHARS: usize = 256;

/// Pull request status filter. Search defaults to `active`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PullRequestStatusFilter {
    #[default]
    Active,
    Abandoned,
    Completed,
    All,
}

/// A project or repository identity reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RepositoryReference {
    /// Canonical repository GUID.
    pub id: String,
    /// Repository name, when upstream reported one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// A person or group attached to a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PullRequestIdentity {
    /// Identity GUID.
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unique_name: Option<String>,
}

/// A reviewer entry embedded in a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PullRequestReviewer {
    pub identity: PullRequestIdentity,
    /// Recorded vote: 10, 5, 0, -5 or -10.
    pub vote: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_required: Option<bool>,
    /// `true` when the reviewer is a group.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_container: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_declined: Option<bool>,
}

/// Completion options recorded on a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PullRequestCompletionOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_strategy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_source_branch: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition_work_items: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bypass_policy: Option<bool>,
}

/// One pull request in a search page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PullRequestSummary {
    pub pull_request_id: u32,
    pub repository: RepositoryReference,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Status as Azure DevOps reports it (for example `active`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_draft: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<PullRequestIdentity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creation_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_ref_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_ref_name: Option<String>,
    /// The first 400 characters of the description. Read the pull request
    /// for the full text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_preview: Option<String>,
    /// `true` when the preview is shorter than the description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_truncated: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
}

/// A pull request with its full description and review state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PullRequest {
    pub pull_request_id: u32,
    pub repository: RepositoryReference,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The complete description as literal Markdown text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_draft: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_ref_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_ref_name: Option<String>,
    /// Full SHA-1 of the last merge source commit, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_commit_id: Option<String>,
    /// Full SHA-1 of the last merge target commit, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_commit_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<PullRequestIdentity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creation_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed_by: Option<PullRequestIdentity>,
    /// Full SHA-1 of the merge commit, once completed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_commit_id: Option<String>,
    pub reviewers: Vec<PullRequestReviewer>,
    /// The identity that enabled auto-complete, when it is enabled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_complete_set_by: Option<PullRequestIdentity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_options: Option<PullRequestCompletionOptions>,
    /// Source repository GUID when the pull request comes from a fork.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fork_source_repository_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
}

/// Parameters of `list_pull_requests`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListPullRequestsParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Restrict the search to one repository (name or GUID).
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 128))]
    pub repository: Option<String>,
    /// `active` by default. `all` includes abandoned and completed.
    #[schemars(with = "NonNullableSchema<PullRequestStatusFilter>")]
    pub status: Option<PullRequestStatusFilter>,
    /// Author identity GUID.
    #[schemars(with = "NonNullableSchema<String>", length(min = 36, max = 36))]
    pub creator_id: Option<String>,
    /// Reviewer identity GUID.
    #[schemars(with = "NonNullableSchema<String>", length(min = 36, max = 36))]
    pub reviewer_id: Option<String>,
    /// Source branch, short (`feature/x`) or full (`refs/heads/feature/x`).
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 256))]
    pub source: Option<String>,
    /// Target branch, short (`main`) or full (`refs/heads/main`).
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 256))]
    pub target: Option<String>,
    /// Page size, 50 by default, at most 100.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 1, max = 100))]
    pub limit: Option<u32>,
    /// Opaque continuation cursor from a previous page.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 2048))]
    pub cursor: Option<String>,
}

/// Parameters of `get_pull_request`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct GetPullRequestParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID, unique within the collection.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
}

/// Validate a pull request ID.
pub(crate) fn validated_pull_request_id(value: u32) -> Result<i64, PrError> {
    if value == 0 || value > MAX_PULL_REQUEST_ID {
        return Err(PrError::invalid_input(
            "pull_request_id",
            format!("must be between 1 and {MAX_PULL_REQUEST_ID}"),
        ));
    }
    Ok(i64::from(value))
}

/// Normalize a short or full branch name to `refs/heads/...`.
///
/// Foreign namespaces (`refs/tags/...`, `refs/pull/...`), invalid Git ref
/// syntax and blank values are refused.
pub(crate) fn normalized_branch_ref(value: &str, field: &str) -> Result<String, PrError> {
    if value.trim() != value || value.is_empty() {
        return Err(PrError::invalid_input(
            field,
            "must be a branch name without surrounding whitespace",
        ));
    }
    if value.chars().count() > MAX_REF_CHARS {
        return Err(PrError::invalid_input(
            field,
            format!("must be at most {MAX_REF_CHARS} characters"),
        ));
    }
    let short = match value.strip_prefix("refs/") {
        Some(rest) => match rest.strip_prefix("heads/") {
            Some(name) => name,
            None => {
                return Err(PrError::invalid_input(
                    field,
                    "must be a branch under refs/heads/",
                ));
            }
        },
        None => value,
    };
    if !is_valid_branch_name(short) {
        return Err(PrError::invalid_input(
            field,
            "is not a valid Git branch name",
        ));
    }
    Ok(format!("refs/heads/{short}"))
}

fn is_valid_branch_name(name: &str) -> bool {
    if name.is_empty()
        || name == "@"
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with('.')
        || name.contains("//")
        || name.contains("..")
        || name.contains("@{")
    {
        return false;
    }
    if name.chars().any(|c| {
        c.is_control() || c.is_whitespace() || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    }) {
        return false;
    }
    name.split('/')
        .all(|component| !component.starts_with('.') && !component.ends_with(".lock"))
}

/// Validate a full SHA-1 commit ID reported by the adapter.
pub(crate) fn observed_commit_id(value: &str, field: &str) -> Result<String, PrError> {
    if value.len() != 40 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(PrError::new(
            PrReason::UpstreamRejected,
            format!("Azure DevOps reported an invalid {field}"),
        ));
    }
    Ok(value.to_ascii_lowercase())
}

/// Validated 40-character lowercase hexadecimal SHA-1 commit ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitId(String);

impl CommitId {
    /// Parse and normalize a caller-supplied 40-character hex SHA-1 commit ID.
    pub fn parse(raw: &str, field: &str) -> Result<Self, PrError> {
        if raw.len() != 40 || !raw.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(PrError::invalid_input(
                field,
                "must be a 40-character hexadecimal SHA-1 commit ID",
            ));
        }
        Ok(Self(raw.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The first [`DESCRIPTION_PREVIEW_CHARS`] characters and whether text was cut.
pub(crate) fn description_preview(description: &str) -> (String, bool) {
    let mut chars = description.chars();
    let preview: String = chars.by_ref().take(DESCRIPTION_PREVIEW_CHARS).collect();
    let truncated = chars.next().is_some();
    (preview, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_names_normalize_to_heads_and_refuse_foreign_namespaces() {
        assert_eq!(
            normalized_branch_ref("main", "source").unwrap(),
            "refs/heads/main"
        );
        assert_eq!(
            normalized_branch_ref("feature/x", "source").unwrap(),
            "refs/heads/feature/x"
        );
        assert_eq!(
            normalized_branch_ref("refs/heads/feature/x", "source").unwrap(),
            "refs/heads/feature/x"
        );
        for invalid in [
            "",
            " main",
            "refs/tags/v1",
            "refs/pull/1/merge",
            "refs/heads/",
            "feature//x",
            "feature/../x",
            "feature/x.lock",
            "feature/.hidden",
            "feature x",
            "feature~1",
            "@",
            "feature/",
        ] {
            assert!(
                normalized_branch_ref(invalid, "source").is_err(),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn previews_cut_at_four_hundred_characters() {
        let text = "é".repeat(500);
        let (preview, truncated) = description_preview(&text);
        assert_eq!(preview.chars().count(), 400);
        assert!(truncated);
        let (preview, truncated) = description_preview(&"x".repeat(400));
        assert_eq!(preview.len(), 400);
        assert!(!truncated);
    }

    #[test]
    fn pull_request_ids_are_positive_and_bounded() {
        assert!(validated_pull_request_id(0).is_err());
        assert_eq!(validated_pull_request_id(7).unwrap(), 7);
        assert!(validated_pull_request_id(MAX_PULL_REQUEST_ID).is_ok());
        assert!(validated_pull_request_id(MAX_PULL_REQUEST_ID + 1).is_err());
    }

    #[test]
    fn status_filter_defaults_to_active() {
        assert_eq!(
            PullRequestStatusFilter::default(),
            PullRequestStatusFilter::Active
        );
    }
}
