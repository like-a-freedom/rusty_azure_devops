//! Integration target for pull request tests. Each task adds one `#[path]`
//! module beside this file.

#[path = "pull_request/authoring.rs"]
mod authoring;
#[path = "pull_request/changes.rs"]
mod changes;
#[path = "pull_request/checks.rs"]
mod checks;
#[path = "pull_request/comments.rs"]
mod comments;
#[path = "pull_request/diff.rs"]
mod diff;
#[path = "pull_request/lifecycle.rs"]
mod lifecycle;
#[path = "pull_request/links.rs"]
mod links;
#[path = "pull_request/queries.rs"]
mod queries;
#[path = "pull_request/repositories.rs"]
mod repositories;
#[path = "pull_request/reviewers.rs"]
mod reviewers;
#[path = "pull_request/support.rs"]
mod support;
#[path = "pull_request/threads.rs"]
mod threads;
