//! Pull request operations shared by the CLI and the MCP tools.
//!
//! This layer owns intent validation, name-to-GUID resolution and bounded
//! paging over the pull request REST port. It never sees a token, raw JSON
//! arguments or a `clap` parse result.

mod authoring;
mod changes;
mod checks;
mod comments;
mod diff;
mod lifecycle;
mod links;
mod queries;
mod repositories;
mod reviewers;
mod threads;

pub use diff::{FileDiffContent, render_diff};

/// A resolved pull request scope used by revision operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrScope {
    pub project_id: String,
    pub repository_id: String,
    pub pull_request_id: i64,
}

use std::future::Future;
use std::sync::Arc;
use std::time::Instant;

use azure_devops_client::pull_request::{
    DEFAULT_OPERATION_BUDGET, PrApiVersion, PrRequestDeadline, PullRequestClient, PullRequestLinks,
};

use crate::domain::pull_request::{
    CursorBinding, Page, PrError, PrReason, PullRequest, Repository, encode_cursor, observed_guid,
    selector_is_guid,
};

/// Read and write operations over Azure Repos pull requests.
///
/// A profile failure disables only this surface: the adapter is stored as a
/// result and every call reports that refusal instead of preventing startup.
#[derive(Clone)]
pub struct PullRequestOperations {
    client: Result<Arc<dyn PullRequestClient>, PrError>,
    links: Result<Arc<dyn PullRequestLinks>, PrError>,
}

struct OperationTrace {
    operation: &'static str,
    api_profile: Option<PrApiVersion>,
    deadline: PrRequestDeadline,
    started: Instant,
    completed: bool,
}

impl OperationTrace {
    fn new(operations: &PullRequestOperations, operation: &'static str) -> Self {
        let client = operations.client.as_ref().ok();
        Self {
            operation,
            api_profile: client.map(|client| client.api_version()),
            deadline: client.map_or_else(
                || PrRequestDeadline::new(DEFAULT_OPERATION_BUDGET),
                |client| client.deadline(),
            ),
            started: Instant::now(),
            completed: false,
        }
    }

    fn record<T>(&mut self, result: &Result<T, PrError>) {
        let classification = result
            .as_ref()
            .map(|_| "success")
            .unwrap_or_else(|error| error.reason.as_str());
        self.completed = true;
        self.log(classification);
    }

    fn log(&self, classification: &str) {
        tracing::info!(
            operation = self.operation,
            api_profile = self
                .api_profile
                .map(PrApiVersion::as_str)
                .unwrap_or("unavailable"),
            request_count = self.deadline.request_count(),
            duration_ms = self.started.elapsed().as_millis() as u64,
            classification,
            "pull request operation completed"
        );
    }
}

impl Drop for OperationTrace {
    fn drop(&mut self) {
        if !self.completed {
            self.log(if std::thread::panicking() {
                "panicked"
            } else {
                "cancelled"
            });
        }
    }
}

impl PullRequestOperations {
    /// Wrap a working pull request REST adapter and its link port.
    pub fn new(git: Arc<dyn PullRequestClient>, links: Arc<dyn PullRequestLinks>) -> Self {
        Self {
            client: Ok(git),
            links: Ok(links),
        }
    }

    /// Operations that report `error` on every call.
    pub fn unavailable(error: PrError) -> Self {
        Self {
            client: Err(error.clone()),
            links: Err(error),
        }
    }

    pub(crate) fn client(&self) -> Result<&Arc<dyn PullRequestClient>, PrError> {
        self.client.as_ref().map_err(Clone::clone)
    }

    pub(crate) fn links(&self) -> Result<&Arc<dyn PullRequestLinks>, PrError> {
        self.links.as_ref().map_err(Clone::clone)
    }

    async fn with_operation<T, F, Fut>(&self, operation: &'static str, run: F) -> Result<T, PrError>
    where
        F: FnOnce(PrRequestDeadline) -> Fut,
        Fut: Future<Output = Result<T, PrError>>,
    {
        let mut trace = OperationTrace::new(self, operation);
        let result = run(trace.deadline.clone()).await;
        trace.record(&result);
        result
    }
}

/// A resolved project and repository pair.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedRepository {
    pub(crate) project: Repository,
    pub(crate) repository: Repository,
}

async fn require_active_pull_request(
    client: &Arc<dyn PullRequestClient>,
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
    deadline: PrRequestDeadline,
) -> Result<PullRequest, PrError> {
    let pull_request = client
        .get_pull_request(project_id, repository_id, pull_request_id, deadline)
        .await
        .map_err(PrError::from)?;
    active_detail(pull_request, project_id, repository_id)
}

fn active_detail(
    pull_request: azure_devops_client::pull_request::PullRequest,
    project_id: &str,
    repository_id: &str,
) -> Result<PullRequest, PrError> {
    let pull_request = queries::detail(pull_request, project_id, repository_id)?;
    if pull_request.status.as_deref() != Some("active") {
        return Err(PrError::new(
            PrReason::InvalidTransition,
            "this write requires an active pull request",
        ));
    }
    Ok(pull_request)
}

fn scope_token(project_id: &str, repository_id: &str, pull_request_id: i64) -> String {
    format!("project:{project_id}:repository:{repository_id}:pull_request:{pull_request_id}")
}

async fn resolve_scope(
    client: &Arc<dyn PullRequestClient>,
    project_selector: &str,
    repository_selector: &str,
    deadline: PrRequestDeadline,
) -> Result<(String, String), PrError> {
    let resolved =
        resolve_repository_scope(client, project_selector, repository_selector, deadline).await?;
    Ok((resolved.project.id, resolved.repository.id))
}

async fn resolve_repository_scope(
    client: &Arc<dyn PullRequestClient>,
    project_selector: &str,
    repository_selector: &str,
    deadline: PrRequestDeadline,
) -> Result<ResolvedRepository, PrError> {
    let project = resolve_project(client, project_selector, deadline.clone()).await?;
    resolve_repository(client, &project, repository_selector, deadline).await
}

/// Resolve a project selector to the verified project id.
pub(crate) async fn resolve_project(
    client: &Arc<dyn PullRequestClient>,
    selector: &str,
    deadline: PrRequestDeadline,
) -> Result<Repository, PrError> {
    let project = client
        .get_project(selector, deadline)
        .await
        .map_err(PrError::from)?;
    let id = observed_guid(&project.id, "project_id")?;
    if selector_is_guid(selector) && !selector.eq_ignore_ascii_case(&id) {
        return Err(PrError::new(
            PrReason::ScopeUnverified,
            "the project returned a different id than the requested GUID",
        ));
    }
    Ok(Repository {
        id,
        name: project.name,
        default_branch: None,
        web_url: None,
    })
}

/// Resolve a repository selector (name or GUID) inside a verified project.
pub(crate) async fn resolve_repository(
    client: &Arc<dyn PullRequestClient>,
    project: &Repository,
    selector: &str,
    deadline: PrRequestDeadline,
) -> Result<ResolvedRepository, PrError> {
    let repositories = client
        .list_repositories(&project.id, deadline)
        .await
        .map_err(PrError::from)?;
    let matches = |repository: &&azure_devops_client::pull_request::PullRequestRepository| {
        if selector_is_guid(selector) {
            repository.id.eq_ignore_ascii_case(selector)
        } else {
            repository.name == selector
        }
    };
    let mut found = repositories.iter().find(matches);
    if found.is_none() && !selector_is_guid(selector) {
        let mut insensitive = repositories
            .iter()
            .filter(|repository| repository.name.eq_ignore_ascii_case(selector));
        found = insensitive.next();
        if insensitive.next().is_some() {
            return Err(PrError::new(
                PrReason::UpstreamRejected,
                format!("more than one repository is named {selector:?}"),
            ));
        }
    }
    let repository = found.ok_or_else(|| {
        PrError::new(
            PrReason::NotFound,
            format!(
                "repository {selector:?} was not found in project {}",
                project.name
            ),
        )
    })?;
    if !repository.project_id.eq_ignore_ascii_case(&project.id) {
        return Err(PrError::new(
            PrReason::ScopeUnverified,
            "the repository does not belong to the addressed project",
        ));
    }
    let id = observed_guid(&repository.id, "repository_id")?;
    let project_id = observed_guid(&repository.project_id, "project_id")?;
    Ok(ResolvedRepository {
        project: Repository {
            id: project_id,
            name: project.name.clone(),
            default_branch: None,
            web_url: None,
        },
        repository: Repository {
            id,
            name: repository.name.clone(),
            default_branch: repository.default_branch.clone(),
            web_url: repository.web_url.clone(),
        },
    })
}

/// Slice an already bounded list into one page and bind its continuation
/// cursor to the operation, API version, scope and filter.
pub(crate) fn paginate<T>(
    items: Vec<T>,
    offset: usize,
    limit: usize,
    binding: &CursorBinding<'_>,
) -> Result<Page<T>, PrError> {
    if offset > items.len() {
        return Err(PrError::invalid_input(
            "cursor",
            "points past the current end of the list",
        ));
    }
    let total = items.len();
    let end = offset.saturating_add(limit).min(total);
    let messages: Vec<T> = items
        .into_iter()
        .skip(offset)
        .take(end.saturating_sub(offset))
        .collect();
    let next_cursor = if end < total {
        Some(encode_cursor(binding, end))
    } else {
        None
    };
    Ok(Page {
        items: messages,
        next_cursor,
    })
}

/// Slice a window that was fetched with one lookahead item.
///
/// `items` starts at `offset` and holds at most `limit + 1` entries. A
/// leftover entry proves a next page exists.
pub(crate) fn paginate_window<T>(
    mut items: Vec<T>,
    offset: usize,
    limit: usize,
    binding: &CursorBinding<'_>,
) -> Result<Page<T>, PrError> {
    let has_more = items.len() > limit;
    items.truncate(limit);
    let next_cursor = if has_more {
        Some(encode_cursor(binding, offset.saturating_add(limit)))
    } else {
        None
    };
    Ok(Page { items, next_cursor })
}
