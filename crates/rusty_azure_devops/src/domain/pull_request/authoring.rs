//! Authoring DTOs: `create_pull_request` and `update_pull_request`.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{NonNullableSchema, PrError};

/// Longest pull request title, in characters.
pub const MAX_TITLE_CHARS: usize = 400;

/// Longest pull request description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 4000;

/// Parameters of `create_pull_request`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct CreatePullRequestParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID. Source and target live in this repository.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Existing source branch, short or full (`refs/heads/...`).
    #[schemars(length(min = 1, max = 256))]
    pub source: String,
    /// Existing target branch, short or full (`refs/heads/...`).
    #[schemars(length(min = 1, max = 256))]
    pub target: String,
    /// Title, 1 to 400 characters.
    #[schemars(length(min = 1, max = 400))]
    pub title: String,
    /// Description as literal Markdown, at most 4000 characters.
    #[schemars(with = "NonNullableSchema<String>", length(max = 4000))]
    pub description: Option<String>,
    /// Create the pull request as a draft. `false` by default.
    #[schemars(with = "NonNullableSchema<bool>")]
    pub draft: Option<bool>,
}

/// Parameters of `update_pull_request`. Only supplied fields change.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdatePullRequestParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    pub pull_request_id: u32,
    /// New title, 1 to 400 characters. Omit to keep the current title.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 400))]
    pub title: Option<String>,
    /// New description as literal Markdown, at most 4000 characters. An empty
    /// string clears it; omit to keep the current description.
    #[schemars(with = "NonNullableSchema<String>", length(max = 4000))]
    pub description: Option<String>,
    /// New target branch, short or full (`refs/heads/...`). Omit to keep it.
    #[schemars(with = "NonNullableSchema<String>", length(min = 1, max = 256))]
    pub target: Option<String>,
}

/// Validate a pull request title.
pub(crate) fn validated_title(value: &str) -> Result<String, PrError> {
    if value.trim().is_empty() {
        return Err(PrError::invalid_input("title", "must not be blank"));
    }
    if value.chars().count() > MAX_TITLE_CHARS {
        return Err(PrError::invalid_input(
            "title",
            format!("must be at most {MAX_TITLE_CHARS} characters"),
        ));
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(PrError::invalid_input(
            "title",
            "must be a single line without control characters",
        ));
    }
    Ok(value.to_string())
}

/// Validate a description. An empty string is valid: it clears the text on an
/// edit and stores an empty description on create. Newlines and tabs are kept
/// because the text is literal Markdown.
pub(crate) fn validated_description(value: &str) -> Result<String, PrError> {
    if value.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(PrError::invalid_input(
            "description",
            format!("must be at most {MAX_DESCRIPTION_CHARS} characters"),
        ));
    }
    if value
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(PrError::invalid_input(
            "description",
            "must not contain control characters other than line breaks and tabs",
        ));
    }
    Ok(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_are_bounded_single_line_text() {
        assert!(validated_title("Fix login").is_ok());
        assert!(validated_title("   ").is_err());
        assert!(validated_title("a\nb").is_err());
        assert!(validated_title(&"x".repeat(400)).is_ok());
        assert!(validated_title(&"x".repeat(401)).is_err());
    }

    #[test]
    fn descriptions_count_characters_and_keep_markdown_newlines() {
        assert_eq!(validated_description("").unwrap(), "");
        assert_eq!(validated_description("a\n\n- b\n").unwrap(), "a\n\n- b\n");
        assert!(validated_description(&"é".repeat(4000)).is_ok());
        assert!(validated_description(&"é".repeat(4001)).is_err());
        assert!(validated_description("a\u{0}b").is_err());
    }
}
