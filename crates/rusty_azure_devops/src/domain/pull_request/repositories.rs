//! Discovery DTOs: repositories in a project and branches in a repository.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{NonNullableSchema, PrError, PrReason};

/// Longest project, repository or branch selector this surface accepts.
pub const MAX_SELECTOR_CHARS: usize = 128;

/// Longest branch prefix this surface accepts.
pub const MAX_PREFIX_CHARS: usize = 256;

/// A Git repository in the addressed project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Repository {
    /// Canonical repository GUID.
    pub id: String,
    pub name: String,
    /// Upstream default branch ref, when reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    /// Portal URL, when upstream reported one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
}

/// A branch head in the addressed repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Branch {
    /// Full ref name under `refs/heads/`.
    pub ref_name: String,
    /// Full 40-character SHA-1 object ID of the branch head.
    pub object_id: String,
}

/// Parameters of `list_repositories`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListRepositoriesParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Page size, 50 by default, at most 100.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 1, max = 100))]
    pub limit: Option<u32>,
    /// Opaque continuation cursor from a previous page.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 2048))]
    pub cursor: Option<String>,
}

/// Parameters of `list_branches`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListBranchesParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Branch name prefix under `refs/heads/` (for example `release/`).
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 256))]
    pub prefix: Option<String>,
    /// Page size, 50 by default, at most 100.
    #[schemars(with = "NonNullableSchema<u32>", range(min = 1, max = 100))]
    pub limit: Option<u32>,
    /// Opaque continuation cursor from a previous page.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 2048))]
    pub cursor: Option<String>,
}

/// Validate a required project or repository selector (name or GUID).
pub(crate) fn validated_selector(value: &str, field: &str) -> Result<String, PrError> {
    let trimmed = value.trim();
    let length = value.chars().count();
    if trimmed.is_empty() || length > MAX_SELECTOR_CHARS {
        return Err(PrError::invalid_input(
            field,
            format!("must be between 1 and {MAX_SELECTOR_CHARS} characters"),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(PrError::invalid_input(
            field,
            "must not contain control characters",
        ));
    }
    Ok(trimmed.to_string())
}

/// Validate and normalize an optional branch prefix under `refs/heads/`.
pub(crate) fn validated_prefix(value: Option<&str>) -> Result<Option<String>, PrError> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || raw.chars().count() > MAX_PREFIX_CHARS {
        return Err(PrError::invalid_input(
            "prefix",
            format!("must be between 1 and {MAX_PREFIX_CHARS} characters"),
        ));
    }
    if trimmed != raw {
        return Err(PrError::invalid_input(
            "prefix",
            "must not start or end with whitespace",
        ));
    }
    if trimmed.starts_with("refs/") || trimmed.starts_with("heads/") {
        return Err(PrError::invalid_input(
            "prefix",
            "must be a branch name prefix under refs/heads/, not a full ref",
        ));
    }
    if trimmed.starts_with('/') || trimmed.contains("//") {
        return Err(PrError::invalid_input(
            "prefix",
            "must not contain empty path components",
        ));
    }
    if trimmed.chars().any(|c| {
        c.is_control() || c.is_whitespace() || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    }) || trimmed.contains("..")
        || trimmed.contains("@{")
    {
        return Err(PrError::invalid_input(
            "prefix",
            "is not a valid Git branch name prefix",
        ));
    }
    Ok(Some(trimmed.to_string()))
}

/// Validate a canonical non-nil GUID reported by the adapter.
pub(crate) fn observed_guid(value: &str, field: &str) -> Result<String, PrError> {
    if !is_guid_strict(value) {
        return Err(PrError::new(
            PrReason::UpstreamRejected,
            format!("Azure DevOps reported an invalid {field}"),
        ));
    }
    Ok(value.to_ascii_lowercase())
}

fn is_guid_strict(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 || value.bytes().all(|byte| byte == b'-' || byte == b'0') {
        return false;
    }
    bytes.iter().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            *byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

/// Validate a full SHA-1 object ID reported by the adapter.
pub(crate) fn observed_object_id(value: &str) -> Result<String, PrError> {
    if value.len() != 40 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(PrError::new(
            PrReason::UpstreamRejected,
            "Azure DevOps reported an invalid branch object ID",
        ));
    }
    Ok(value.to_ascii_lowercase())
}

/// Validate a branch ref reported by the adapter.
pub(crate) fn observed_branch_ref(value: &str) -> Result<String, PrError> {
    if !value.starts_with("refs/heads/")
        || value.len() <= "refs/heads/".len()
        || value.chars().any(char::is_control)
    {
        return Err(PrError::new(
            PrReason::UpstreamRejected,
            "Azure DevOps reported a branch outside refs/heads/",
        ));
    }
    Ok(value.to_string())
}

/// Return whether the selector is a syntactically valid non-nil GUID.
pub(crate) fn selector_is_guid(value: &str) -> bool {
    is_guid_strict(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_reject_blank_and_control_text() {
        assert_eq!(
            validated_selector(" Delivery ", "project").unwrap(),
            "Delivery"
        );
        assert!(validated_selector("   ", "project").is_err());
        assert!(validated_selector("a\nb", "project").is_err());
        assert!(validated_selector(&"x".repeat(129), "project").is_err());
        assert!(validated_selector(&"x".repeat(128), "project").is_ok());
    }

    #[test]
    fn branch_prefixes_reject_foreign_refs_and_control_text() {
        assert_eq!(validated_prefix(None).unwrap(), None);
        assert_eq!(
            validated_prefix(Some("feature/")).unwrap(),
            Some("feature/".to_string())
        );
        for invalid in [
            "",
            " refs/heads/main",
            "refs/heads/main",
            "heads/main",
            "/main",
            "feature//x",
            "feature/../x",
            "feature/x~1",
            "feature/x?",
            "feature/x y",
        ] {
            assert!(validated_prefix(Some(invalid)).is_err(), "{invalid:?}");
        }
    }
}
