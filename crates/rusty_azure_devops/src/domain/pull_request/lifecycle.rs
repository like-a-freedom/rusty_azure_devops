//! Lifecycle DTOs: `abandon_pull_request` and `reactivate_pull_request`.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::NonNullableSchema;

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
