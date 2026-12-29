mod comment;
mod dashboard;
mod helpers;
mod link;
mod project;
mod pull_request;
mod query;
mod work_item;

pub use comment::CommentOperations;
pub use dashboard::DashboardOperations;
pub use link::LinkOperations;
pub use project::ProjectLookup;
pub use pull_request::{FileDiffContent, PrScope, PullRequestOperations, render_diff};
pub use query::QueryOperations;
pub use work_item::{CreateWorkItemError, WorkItemOperations};

#[derive(Debug, Clone, Default)]
pub struct ServiceConfig {
    pub base_url: Option<String>,
    pub default_project: Option<String>,
    pub token_present: bool,
}
