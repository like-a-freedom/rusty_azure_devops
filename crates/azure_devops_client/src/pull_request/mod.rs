//! Dedicated REST adapter for Azure Repos pull requests.
//!
//! The port reflects the public pull-request contract: typed values, explicit
//! project and repository scope, one dispatch per mutation and bounded reads.
//! Endpoint DTOs stay private to this crate; the operations layer only sees
//! the values exported here.

mod http;
mod identity;
mod models;
mod profile;

pub use identity::IdentityId;
pub use profile::{AutoCompleteClearEncoding, PrApiVersion, PrProfileCapabilities};

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Method;
use url::Url;

use http::{Dispatch, PrHttp};
use identity::ConnectionDataRecord;
use models::{
    ChangeEntryRecord, ChangePageRecord, CommentRecord, CommitRecord, IterationRecord, ProjectRef,
    PullRequestRecord, RefRecord, RepositoryRecord, ThreadRecord,
};

/// Default operation budget: 30 seconds, shared by all requests of one call.
pub const DEFAULT_OPERATION_BUDGET: Duration = Duration::from_secs(30);

/// A personal access token that stays distinct from ordinary strings.
#[derive(Clone, Default)]
pub struct PersonalAccessToken(String);

impl PersonalAccessToken {
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl From<String> for PersonalAccessToken {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for PersonalAccessToken {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl fmt::Debug for PersonalAccessToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PersonalAccessToken([REDACTED])")
    }
}

/// Whether a failed write was stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrWriteOutcome {
    NotApplied,
    Unknown,
    Applied,
}

impl PrWriteOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotApplied => "not_applied",
            Self::Unknown => "unknown",
            Self::Applied => "applied",
        }
    }
}

/// The result of a confirmed write.
#[derive(Clone, Debug, PartialEq)]
pub enum PrMutation<T> {
    Applied(T),
    AppliedWithoutResult,
}

/// Limited classification of a client failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrClientErrorKind {
    InvalidArgument,
    ConfigurationError,
    UnsupportedApiVersion,
    UnsupportedOperation,
    NotFound,
    Unauthenticated,
    AccessDenied,
    Conflict,
    Throttled,
    Redirect,
    UpstreamRejected,
    UpstreamUnavailable,
    UnexpectedResponse,
    ResponseTooLarge,
    Timeout,
    Transport,
    DeadlineExceeded,
    WriteOutcomeUnknown,
    IdentityUnavailable,
}

impl PrClientErrorKind {
    pub fn reason(self) -> &'static str {
        match self {
            Self::InvalidArgument => "invalid_input",
            Self::ConfigurationError => "configuration_error",
            Self::UnsupportedApiVersion => "unsupported_api_version",
            Self::UnsupportedOperation => "unsupported_operation",
            Self::NotFound => "not_found",
            Self::Unauthenticated => "unauthenticated",
            Self::AccessDenied => "access_denied",
            Self::Conflict => "revision_conflict",
            Self::Throttled => "throttled",
            Self::Redirect => "upstream_rejected",
            Self::UpstreamRejected | Self::UnexpectedResponse => "upstream_rejected",
            Self::UpstreamUnavailable
            | Self::Timeout
            | Self::Transport
            | Self::DeadlineExceeded => "upstream_unavailable",
            Self::ResponseTooLarge => "response_too_large",
            Self::WriteOutcomeUnknown => "write_outcome_unknown",
            Self::IdentityUnavailable => "identity_unavailable",
        }
    }
}

/// A classified pull request client failure. The detail never contains an
/// upstream body, header, token or repository content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrClientError {
    kind: PrClientErrorKind,
    detail: String,
    status: Option<u16>,
    write_outcome: Option<PrWriteOutcome>,
    retry_after: Option<Duration>,
}

impl PrClientError {
    pub fn new(kind: PrClientErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            status: None,
            write_outcome: None,
            retry_after: None,
        }
    }

    pub fn with_status(kind: PrClientErrorKind, status: u16, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            status: Some(status),
            write_outcome: None,
            retry_after: None,
        }
    }

    pub fn write_unknown(context: &str, reason: &str) -> Self {
        Self {
            kind: PrClientErrorKind::WriteOutcomeUnknown,
            detail: format!("{context}: the change could not be confirmed ({reason})"),
            status: None,
            write_outcome: Some(PrWriteOutcome::Unknown),
            retry_after: None,
        }
    }

    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(PrClientErrorKind::NotFound, detail)
    }

    pub fn unsupported_operation(detail: impl Into<String>) -> Self {
        Self::new(PrClientErrorKind::UnsupportedOperation, detail)
    }

    pub fn invalid_argument(detail: impl Into<String>) -> Self {
        Self::new(PrClientErrorKind::InvalidArgument, detail)
    }

    pub fn with_write_outcome(mut self, outcome: Option<PrWriteOutcome>) -> Self {
        self.write_outcome = outcome;
        self
    }

    pub fn with_retry_after(mut self, retry_after: Option<Duration>) -> Self {
        self.retry_after = retry_after;
        self
    }

    pub fn kind(&self) -> PrClientErrorKind {
        self.kind
    }

    pub fn reason(&self) -> &'static str {
        self.kind.reason()
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }

    pub fn status(&self) -> Option<u16> {
        self.status
    }

    pub fn write_outcome(&self) -> Option<PrWriteOutcome> {
        self.write_outcome
    }

    pub fn retry_after(&self) -> Option<Duration> {
        self.retry_after
    }

    pub(crate) fn is_retryable(&self) -> bool {
        matches!(
            self.kind,
            PrClientErrorKind::Timeout
                | PrClientErrorKind::Transport
                | PrClientErrorKind::UpstreamUnavailable
                | PrClientErrorKind::Throttled
        )
    }
}

impl fmt::Display for PrClientError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.reason(), self.detail)
    }
}

impl std::error::Error for PrClientError {}

/// Budget shared by every request of one logical operation.
#[derive(Clone, Debug)]
pub struct PrRequestDeadline {
    started: tokio::time::Instant,
    budget: Duration,
    request_count: Arc<AtomicUsize>,
}

impl PrRequestDeadline {
    pub fn new(budget: Duration) -> Self {
        Self {
            started: tokio::time::Instant::now(),
            budget,
            request_count: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn record_request(&self) {
        self.request_count.fetch_add(1, Ordering::Relaxed);
    }

    pub fn request_count(&self) -> usize {
        self.request_count.load(Ordering::Relaxed)
    }

    pub fn remaining(&self) -> Duration {
        self.budget.saturating_sub(self.started.elapsed())
    }

    pub(crate) fn request_timeout(
        &self,
        write: bool,
        context: &'static str,
    ) -> Result<Duration, PrClientError> {
        let remaining = self.remaining();
        if remaining.is_zero() {
            let error = PrClientError::new(
                PrClientErrorKind::DeadlineExceeded,
                format!("{context}: the operation deadline expired"),
            );
            return Err(if write {
                error.with_write_outcome(Some(PrWriteOutcome::NotApplied))
            } else {
                error
            });
        }
        Ok(remaining.min(http::REQUEST_TIMEOUT))
    }
}

/// A project in the configured collection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestProject {
    pub id: String,
    pub name: String,
}

/// A Git repository in the addressed project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestRepository {
    pub id: String,
    pub name: String,
    pub project_id: String,
    pub project_name: String,
    pub default_branch: Option<String>,
    pub web_url: Option<String>,
    pub remote_url: Option<String>,
    pub is_fork: Option<bool>,
}

/// A branch head returned by the refs endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestBranch {
    pub ref_name: String,
    pub object_id: String,
}

/// An identity attached to a pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestIdentity {
    pub id: String,
    pub display_name: Option<String>,
    pub unique_name: Option<String>,
}

impl From<models::IdentityRef> for PullRequestIdentity {
    fn from(identity: models::IdentityRef) -> Self {
        Self {
            id: identity.id,
            display_name: identity.display_name,
            unique_name: identity.unique_name,
        }
    }
}

/// A reviewer entry as embedded in a pull request or returned by the
/// reviewers endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestReviewer {
    pub identity: PullRequestIdentity,
    pub vote: i64,
    pub is_required: Option<bool>,
    pub is_container: Option<bool>,
    pub has_declined: Option<bool>,
    pub voted_for: Vec<PullRequestIdentity>,
}

/// Completion options recorded on a pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestCompletionOptions {
    pub merge_strategy: Option<String>,
    pub delete_source_branch: Option<bool>,
    pub transition_work_items: Option<bool>,
    pub bypass_policy: Option<bool>,
}

/// A pull request as exposed by the client port. Absent upstream values stay
/// `None`; nothing is defaulted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequest {
    pub id: i64,
    pub repository_id: Option<String>,
    pub repository_name: Option<String>,
    /// Portal URL of the repository, used to derive the pull request web URL.
    pub repository_web_url: Option<String>,
    pub project_id: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub is_draft: Option<bool>,
    pub source_ref_name: Option<String>,
    pub target_ref_name: Option<String>,
    pub merge_status: Option<String>,
    pub created_by: Option<PullRequestIdentity>,
    pub creation_date: Option<String>,
    pub closed_date: Option<String>,
    pub closed_by: Option<PullRequestIdentity>,
    pub last_merge_source_commit: Option<String>,
    pub last_merge_target_commit: Option<String>,
    pub last_merge_commit: Option<String>,
    pub reviewers: Vec<PullRequestReviewer>,
    pub auto_complete_set_by: Option<PullRequestIdentity>,
    pub completion_options: Option<PullRequestCompletionOptions>,
    /// The source repository when the pull request comes from a fork.
    pub fork_source_repository_id: Option<String>,
    pub supports_iterations: Option<bool>,
    pub artifact_id: Option<String>,
    pub url: Option<String>,
}

impl TryFrom<PullRequestRecord> for PullRequest {
    type Error = PrClientError;

    fn try_from(record: PullRequestRecord) -> Result<Self, Self::Error> {
        if record.pull_request_id <= 0 {
            return Err(PrClientError::new(
                PrClientErrorKind::UnexpectedResponse,
                "a pull request carries no positive ID",
            ));
        }
        let commit = |value: Option<models::CommitRef>| {
            value
                .map(|commit| commit.commit_id)
                .filter(|id| !id.trim().is_empty())
        };
        let identity = |value: Option<models::IdentityRef>| {
            value
                .filter(|identity| !identity.id.trim().is_empty())
                .map(PullRequestIdentity::from)
        };
        let auto_complete_identity = |value: Option<models::IdentityRef>| {
            value
                .filter(|identity| {
                    let trimmed = identity.id.trim();
                    !trimmed.is_empty() && trimmed != "00000000-0000-0000-0000-000000000000"
                })
                .map(PullRequestIdentity::from)
        };
        let (repository_id, repository_name, repository_web_url, project_id) =
            match record.repository {
                Some(repository) => (
                    Some(repository.id).filter(|id| !id.trim().is_empty()),
                    repository.name.filter(|name| !name.trim().is_empty()),
                    repository.web_url.filter(|url| !url.trim().is_empty()),
                    repository
                        .project
                        .map(|project| project.id)
                        .filter(|id| !id.trim().is_empty()),
                ),
                None => (None, None, None, None),
            };
        let reviewers = record
            .reviewers
            .into_iter()
            .filter(|reviewer| !reviewer.id.trim().is_empty())
            .map(into_reviewer)
            .collect();
        Ok(Self {
            id: record.pull_request_id,
            repository_id,
            repository_name,
            repository_web_url,
            project_id,
            title: record.title,
            description: record.description,
            status: record.status,
            is_draft: record.is_draft,
            source_ref_name: record.source_ref_name,
            target_ref_name: record.target_ref_name,
            merge_status: record.merge_status,
            created_by: identity(record.created_by),
            creation_date: record.creation_date,
            closed_date: record.closed_date,
            closed_by: identity(record.closed_by),
            last_merge_source_commit: commit(record.last_merge_source_commit),
            last_merge_target_commit: commit(record.last_merge_target_commit),
            last_merge_commit: commit(record.last_merge_commit),
            reviewers,
            auto_complete_set_by: auto_complete_identity(record.auto_complete_set_by),
            completion_options: record.completion_options.map(|options| {
                PullRequestCompletionOptions {
                    merge_strategy: options.merge_strategy,
                    delete_source_branch: options.delete_source_branch,
                    transition_work_items: options.transition_work_items,
                    bypass_policy: options.bypass_policy,
                }
            }),
            fork_source_repository_id: record
                .fork_source
                .and_then(|fork| fork.repository)
                .map(|repository| repository.id)
                .filter(|id| !id.trim().is_empty()),
            supports_iterations: record.supports_iterations,
            artifact_id: record.artifact_id.filter(|id| !id.trim().is_empty()),
            url: record.url,
        })
    }
}

/// Status filter of a pull request search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullRequestSearchStatus {
    Active,
    Abandoned,
    Completed,
    All,
}

impl PullRequestSearchStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Abandoned => "abandoned",
            Self::Completed => "completed",
            Self::All => "all",
        }
    }
}

/// A code anchor attached to a review thread, when the thread is inline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestThreadContext {
    pub file_path: Option<String>,
    pub left_file_start: Option<PullRequestThreadPosition>,
    pub left_file_end: Option<PullRequestThreadPosition>,
    pub right_file_start: Option<PullRequestThreadPosition>,
    pub right_file_end: Option<PullRequestThreadPosition>,
}

/// A line and offset inside a thread anchor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestThreadPosition {
    pub line: i64,
    pub offset: i64,
}

/// One comment inside a review thread. Deleted comments keep their identity
/// and parent link but hide their content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestComment {
    pub id: i64,
    pub parent_comment_id: i64,
    pub author: Option<PullRequestIdentity>,
    pub content: Option<String>,
    pub comment_type: Option<String>,
    pub published_date: Option<String>,
    pub last_updated_date: Option<String>,
    pub last_content_updated_date: Option<String>,
    pub is_deleted: Option<bool>,
    pub deleted_date: Option<String>,
}

/// Iteration and change-tracking metadata attached to an inline thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestThreadTrackingContext {
    pub change_tracking_id: Option<i64>,
    pub first_comparing_iteration: Option<i64>,
    pub second_comparing_iteration: Option<i64>,
}

/// Which side of the diff an inline anchor targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewThreadAnchorSide {
    Left,
    Right,
}

/// Code anchor attached when creating an inline review thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewThreadAnchor {
    pub iteration: u32,
    pub compare_to: u32,
    pub change_tracking_id: u32,
    pub file_path: String,
    pub side: NewThreadAnchorSide,
    pub start_line: u32,
    pub start_offset: u32,
    pub end_line: u32,
    pub end_offset: u32,
}

/// A review thread with its comments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestThread {
    pub id: i64,
    pub status: Option<String>,
    pub comments: Vec<PullRequestComment>,
    pub thread_context: Option<PullRequestThreadContext>,
    pub pull_request_thread_context: Option<PullRequestThreadTrackingContext>,
    pub published_date: Option<String>,
    pub last_updated_date: Option<String>,
    pub is_deleted: Option<bool>,
}

impl From<models::ThreadPosition> for PullRequestThreadPosition {
    fn from(position: models::ThreadPosition) -> Self {
        Self {
            line: position.line,
            offset: position.offset,
        }
    }
}

impl From<models::ThreadContextRecord> for PullRequestThreadContext {
    fn from(record: models::ThreadContextRecord) -> Self {
        Self {
            file_path: record.file_path.filter(|path| !path.trim().is_empty()),
            left_file_start: record.left_file_start.map(Into::into),
            left_file_end: record.left_file_end.map(Into::into),
            right_file_start: record.right_file_start.map(Into::into),
            right_file_end: record.right_file_end.map(Into::into),
        }
    }
}

impl From<models::CommentRecord> for PullRequestComment {
    fn from(record: models::CommentRecord) -> Self {
        let deleted = record.is_deleted == Some(true);
        Self {
            id: record.id,
            parent_comment_id: record.parent_comment_id,
            author: record
                .author
                .filter(|identity| !identity.id.trim().is_empty())
                .map(PullRequestIdentity::from),
            // Deleted content is hidden; the tombstone stays for replies.
            content: if deleted { None } else { record.content },
            comment_type: record.comment_type,
            published_date: record.published_date,
            last_updated_date: record.last_updated_date,
            last_content_updated_date: record.last_content_updated_date,
            is_deleted: record.is_deleted,
            deleted_date: record.deleted_date,
        }
    }
}

impl TryFrom<models::ThreadRecord> for PullRequestThread {
    type Error = PrClientError;

    fn try_from(record: models::ThreadRecord) -> Result<Self, Self::Error> {
        if record.id <= 0 {
            return Err(PrClientError::new(
                PrClientErrorKind::UnexpectedResponse,
                "a review thread carries no positive ID",
            ));
        }
        let thread_deleted = record.is_deleted == Some(true);
        let mut comments: Vec<PullRequestComment> =
            record.comments.into_iter().map(Into::into).collect();
        if thread_deleted {
            // A deleted thread never exposes content, even when included on
            // request through include_deleted.
            for comment in &mut comments {
                comment.content = None;
            }
        }
        Ok(Self {
            id: record.id,
            status: record.status,
            comments,
            thread_context: record.thread_context.map(Into::into),
            pull_request_thread_context: record.pull_request_thread_context.map(|tracking| {
                PullRequestThreadTrackingContext {
                    change_tracking_id: tracking.change_tracking_id,
                    first_comparing_iteration: tracking
                        .iteration_context
                        .as_ref()
                        .and_then(|iter| iter.first_comparing_iteration),
                    second_comparing_iteration: tracking
                        .iteration_context
                        .as_ref()
                        .and_then(|iter| iter.second_comparing_iteration),
                }
            }),
            published_date: record.published_date,
            last_updated_date: record.last_updated_date,
            is_deleted: record.is_deleted,
        })
    }
}

/// A commit author or committer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestCommitIdentity {
    pub name: Option<String>,
    pub email: Option<String>,
    pub date: Option<String>,
}

/// One commit of a pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestCommit {
    pub commit_id: String,
    pub author: Option<PullRequestCommitIdentity>,
    pub committer: Option<PullRequestCommitIdentity>,
    pub comment: Option<String>,
    pub url: Option<String>,
}

/// One iteration of a pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestIteration {
    pub id: i64,
    pub source_commit_id: Option<String>,
    pub target_commit_id: Option<String>,
    pub common_commit_id: Option<String>,
    pub created_date: Option<String>,
    pub updated_date: Option<String>,
    pub reason: Option<String>,
}

/// One change between two iterations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestChange {
    pub change_tracking_id: i64,
    pub change_type: Option<String>,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub old_object_id: Option<String>,
    pub new_object_id: Option<String>,
    pub git_object_type: Option<String>,
    pub is_folder: bool,
}

impl From<models::GitUserDate> for PullRequestCommitIdentity {
    fn from(user: models::GitUserDate) -> Self {
        Self {
            name: user.name,
            email: user.email,
            date: user.date,
        }
    }
}

impl From<models::CommitRecord> for PullRequestCommit {
    fn from(record: models::CommitRecord) -> Self {
        Self {
            commit_id: record.commit_id,
            author: record.author.map(Into::into),
            committer: record.committer.map(Into::into),
            comment: record.comment,
            url: record.url,
        }
    }
}

impl From<models::IterationRecord> for PullRequestIteration {
    fn from(record: models::IterationRecord) -> Self {
        let commit = |value: Option<models::CommitRef>| {
            value
                .map(|commit| commit.commit_id)
                .filter(|id| !id.trim().is_empty())
        };
        Self {
            id: record.id,
            source_commit_id: commit(record.source_ref_commit),
            target_commit_id: commit(record.target_ref_commit),
            common_commit_id: commit(record.common_ref_commit),
            created_date: record.created_date,
            updated_date: record.updated_date,
            reason: record.reason,
        }
    }
}

/// One page request of a pull request search. `top` is the number of items
/// to fetch, so a caller can ask for one extra item to detect a next page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestSearch {
    /// Restrict the search to one repository (GUID). `None` searches the
    /// whole project.
    pub repository_id: Option<String>,
    pub status: PullRequestSearchStatus,
    pub creator_id: Option<String>,
    pub reviewer_id: Option<String>,
    pub source_ref_name: Option<String>,
    pub target_ref_name: Option<String>,
    pub skip: u32,
    pub top: u32,
}

/// A new pull request. Both refs are full `refs/heads/...` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPullRequest {
    pub title: String,
    pub source_ref_name: String,
    pub target_ref_name: String,
    pub description: Option<String>,
    pub is_draft: bool,
}

/// Completion options written when enabling auto-complete or completing a PR.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullRequestCompletionOptionsPatch {
    pub merge_strategy: String,
    pub merge_commit_message: Option<String>,
    pub delete_source_branch: bool,
    pub transition_work_items: bool,
    pub bypass_policy: bool,
}

/// Auto-complete configuration sent on `PATCH pullrequests/{id}`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullRequestAutoCompletePatch {
    pub set_by_id: String,
    pub completion_options: Option<PullRequestCompletionOptionsPatch>,
}

/// Request payload for completing a pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletePullRequest {
    pub expected_source_commit: String,
    pub completion_options: PullRequestCompletionOptionsPatch,
}

/// Fields to change on an existing pull request. Only `Some` fields are sent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullRequestPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub target_ref_name: Option<String>,
    /// Lifecycle status such as `active` or `abandoned`.
    pub status: Option<String>,
    /// Draft flag toggle (`false` publishes, `true` converts to draft).
    pub is_draft: Option<bool>,
    /// Auto-complete setting: `Some(Some(_))` enables, `Some(None)` clears.
    pub auto_complete: Option<Option<PullRequestAutoCompletePatch>>,
}

impl PullRequestPatch {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.description.is_none()
            && self.target_ref_name.is_none()
            && self.status.is_none()
            && self.is_draft.is_none()
            && self.auto_complete.is_none()
    }
}

/// The addressed comment scope inside one review thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentTarget<'a> {
    pub project_id: &'a str,
    pub repository_id: &'a str,
    pub pull_request_id: i64,
    pub thread_id: i64,
}

/// The addressed review thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadTarget<'a> {
    pub project_id: &'a str,
    pub repository_id: &'a str,
    pub pull_request_id: i64,
    pub thread_id: i64,
}

/// Public port for the Git pull request surface.
#[async_trait]
pub trait PullRequestClient: Send + Sync {
    fn api_version(&self) -> PrApiVersion;
    fn capabilities(&self) -> PrProfileCapabilities {
        self.api_version().capabilities()
    }
    fn collection_base(&self) -> &str;
    fn deadline(&self) -> PrRequestDeadline;

    async fn get_project(
        &self,
        project: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PullRequestProject, PrClientError>;

    async fn list_repositories(
        &self,
        project_id: &str,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestRepository>, PrClientError>;

    async fn list_refs(
        &self,
        project_id: &str,
        repository_id: &str,
        prefix: Option<&str>,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestBranch>, PrClientError>;

    /// Search pull requests in a project or one repository, one `skip`/`top`
    /// page at a time.
    async fn list_pull_requests(
        &self,
        project_id: &str,
        search: &PullRequestSearch,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequest>, PrClientError>;

    /// Read one pull request through its repository route.
    async fn get_pull_request(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<PullRequest, PrClientError>;

    /// Create a pull request. The request is dispatched at most once; an
    /// acknowledged write whose body cannot be read is
    /// [`PrMutation::AppliedWithoutResult`].
    async fn create_pull_request(
        &self,
        project_id: &str,
        repository_id: &str,
        new: &NewPullRequest,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequest>, PrClientError>;

    /// Edit a pull request. Only the fields set on `patch` are sent. The
    /// request is dispatched at most once.
    async fn update_pull_request(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        patch: &PullRequestPatch,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequest>, PrClientError>;

    /// Complete a pull request with explicit source commit and completion
    /// options (never deleting source branches, transitioning WorkItems, or
    /// bypassing policies). The request is dispatched at most once.
    async fn complete_pull_request(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        request: &CompletePullRequest,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequest>, PrClientError>;

    /// Read every review thread of a pull request.
    async fn list_pull_request_threads(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestThread>, PrClientError>;

    /// Read one review thread.
    async fn get_pull_request_thread(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        thread_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<PullRequestThread, PrClientError>;

    /// Start a review thread with one root text comment and an optional
    /// inline code anchor. The request is dispatched at most once.
    async fn create_pull_request_thread(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        content: &str,
        anchor: Option<&NewThreadAnchor>,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequestThread>, PrClientError>;

    /// Read the commits of a pull request.
    async fn list_pull_request_commits(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestCommit>, PrClientError>;

    /// Read the iterations of a pull request.
    async fn list_pull_request_iterations(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestIteration>, PrClientError>;

    /// Read every change of an iteration comparison.
    async fn list_pull_request_changes(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        iteration: u32,
        compare_to: u32,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestChange>, PrClientError>;

    /// Read raw item bytes at an exact commit SHA-1, capped at `max_bytes`.
    async fn get_item_content(
        &self,
        project_id: &str,
        repository_id: &str,
        path: &str,
        commit_id: &str,
        max_bytes: usize,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<u8>, PrClientError>;

    /// Change the status of a review thread. The request is dispatched at
    /// most once.
    async fn update_pull_request_thread(
        &self,
        target: &ThreadTarget<'_>,
        status: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequestThread>, PrClientError>;

    /// Resolve the authenticated user through `connectionData`.
    async fn authenticated_user(
        &self,
        deadline: PrRequestDeadline,
    ) -> Result<IdentityId, PrClientError>;

    /// Reply to a comment in a review thread. The request is dispatched at
    /// most once.
    async fn reply_pull_request_comment(
        &self,
        target: &CommentTarget<'_>,
        parent_comment_id: i64,
        content: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequestComment>, PrClientError>;

    /// Edit the content of a review comment. The request is dispatched at
    /// most once.
    async fn update_pull_request_comment(
        &self,
        target: &CommentTarget<'_>,
        comment_id: i64,
        content: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequestComment>, PrClientError>;

    /// Delete a review comment. The request is dispatched at most once.
    async fn delete_pull_request_comment(
        &self,
        target: &CommentTarget<'_>,
        comment_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<()>, PrClientError>;

    /// Read all reviewers assigned to a pull request.
    async fn list_pull_request_reviewers(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestReviewer>, PrClientError>;

    /// Assign a reviewer or cast the caller's vote. The request is dispatched
    /// at most once.
    #[allow(clippy::too_many_arguments)]
    async fn upsert_pull_request_reviewer(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        reviewer_id: &str,
        vote: i64,
        is_required: Option<bool>,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequestReviewer>, PrClientError>;

    /// Remove a reviewer assignment. The request is dispatched at most once.
    async fn delete_pull_request_reviewer(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        reviewer_id: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<()>, PrClientError>;

    /// Read WorkItems associated with a pull request via the Git API.
    async fn list_pull_request_work_items(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestWorkItemRef>, PrClientError>;

    /// Exhaustively read statuses attached to a pull request.
    async fn list_pull_request_statuses(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestStatus>, PrClientError>;

    /// Exhaustively read policy evaluations for a CodeReview artifact.
    async fn list_policy_evaluations(
        &self,
        project_id: &str,
        artifact_id: &str,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PolicyEvaluation>, PrClientError>;
}

/// A WorkItem association returned by the Git pull request workitems endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestWorkItemRef {
    pub id: String,
    pub url: String,
}

/// A status attached to a pull request or iteration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestStatus {
    pub id: Option<i64>,
    pub state: Option<String>,
    pub description: Option<String>,
    pub name: Option<String>,
    pub genre: Option<String>,
    pub iteration_id: Option<i64>,
    pub target_url: Option<String>,
}

/// A policy evaluation attached to a CodeReview artifact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyEvaluation {
    pub evaluation_id: String,
    pub configuration_id: Option<String>,
    pub policy_type_id: Option<String>,
    pub policy_type_name: Option<String>,
    pub status: Option<String>,
    pub is_enabled: Option<bool>,
    pub is_blocking: Option<bool>,
    pub details_url: Option<String>,
    pub context: Option<serde_json::Value>,
    pub settings: Option<serde_json::Value>,
}

/// One relation attached to a WorkItem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkItemRelation {
    pub rel: Option<String>,
    pub url: String,
    pub name: Option<String>,
}

/// Revision-stamped WorkItem relations snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelationSnapshot {
    pub id: i32,
    pub rev: i32,
    pub team_project: Option<String>,
    pub relations: Vec<WorkItemRelation>,
}

/// One revision-guarded artifact relation edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArtifactEdit {
    Add {
        url: String,
        comment: Option<String>,
    },
    Remove {
        index: usize,
    },
}

/// Narrow port for revision-guarded WorkItem artifact links.
///
/// Keeping this port distinct ensures pull request calls never mutate
/// unrelated WIT relations.
#[async_trait]
pub trait PullRequestLinks: Send + Sync {
    async fn read(
        &self,
        project_id: &str,
        id: i32,
        deadline: PrRequestDeadline,
    ) -> Result<RelationSnapshot, PrClientError>;

    async fn patch(
        &self,
        project_id: &str,
        id: i32,
        rev: i32,
        edit: &ArtifactEdit,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<i32>, PrClientError>;
}

/// Configuration for [`AzurePullRequestClient`].
#[derive(Clone)]
pub struct PullRequestClientConfig {
    pub endpoint: String,
    pub organization: Option<String>,
    pub pat: PersonalAccessToken,
    pub ca_cert: Option<String>,
    pub api_version: Option<String>,
    pub max_body_bytes: usize,
    pub operation_budget: Duration,
    /// Optional override for verified profile capabilities (testing).
    pub capabilities_override: Option<PrProfileCapabilities>,
}

impl fmt::Debug for PullRequestClientConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PullRequestClientConfig")
            .field("endpoint", &self.endpoint)
            .field("organization", &self.organization)
            .field("pat", &"[REDACTED]")
            .field("ca_cert", &self.ca_cert)
            .field("api_version", &self.api_version)
            .field("max_body_bytes", &self.max_body_bytes)
            .field("operation_budget", &self.operation_budget)
            .finish()
    }
}

impl PullRequestClientConfig {
    pub fn new(endpoint: impl Into<String>, pat: impl Into<PersonalAccessToken>) -> Self {
        Self {
            endpoint: endpoint.into(),
            organization: None,
            pat: pat.into(),
            ca_cert: None,
            api_version: None,
            max_body_bytes: http::MAX_BODY_BYTES,
            operation_budget: DEFAULT_OPERATION_BUDGET,
            capabilities_override: None,
        }
    }
}

/// `reqwest`-backed implementation of [`PullRequestClient`].
pub struct AzurePullRequestClient {
    http: PrHttp,
    api: PrApiVersion,
    capabilities: PrProfileCapabilities,
    collection_base: String,
    operation_budget: Duration,
}

impl fmt::Debug for AzurePullRequestClient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AzurePullRequestClient")
            .field("api", &self.api)
            .field("collection_base", &self.collection_base)
            .finish_non_exhaustive()
    }
}

impl AzurePullRequestClient {
    pub fn new(config: PullRequestClientConfig) -> Result<Self, PrClientError> {
        if config.pat.is_empty() {
            return Err(PrClientError::new(
                PrClientErrorKind::ConfigurationError,
                "a personal access token is required for the pull request API",
            ));
        }
        let endpoint = config.endpoint.trim().trim_end_matches('/');
        let endpoint_url = crate::resilience::parse_secure_endpoint(endpoint).map_err(|error| {
            PrClientError::new(PrClientErrorKind::ConfigurationError, error.to_string())
        })?;
        if endpoint_url.query().is_some() || endpoint_url.fragment().is_some() {
            return Err(PrClientError::new(
                PrClientErrorKind::ConfigurationError,
                "the Azure DevOps endpoint must not carry a query or fragment",
            ));
        }
        let api = match config.api_version.as_deref() {
            Some(raw) => PrApiVersion::parse(raw).ok_or_else(|| {
                PrClientError::new(
                    PrClientErrorKind::UnsupportedApiVersion,
                    format!("the configured api version {raw:?} is not one of 6.0, 7.0, 7.1"),
                )
            })?,
            None => profile::default_api_version(&endpoint_url),
        };
        let base = collection_base(
            &endpoint_url,
            config.organization.as_deref(),
            profile::has_collection_segment(&endpoint_url),
        )?;
        let collection_base = base.as_str().trim_end_matches('/').to_string();
        let http = PrHttp::new(
            base,
            config.pat,
            config.ca_cert.as_deref(),
            config.max_body_bytes,
        )?;
        let capabilities = config
            .capabilities_override
            .unwrap_or_else(|| api.capabilities());
        Ok(Self {
            http,
            api,
            capabilities,
            collection_base,
            operation_budget: config.operation_budget,
        })
    }

    fn dispatch(
        &self,
        context: &'static str,
        method: Method,
        segments: Vec<String>,
        api_version: &'static str,
    ) -> Dispatch<'static> {
        Dispatch::new(context, method, segments, api_version)
    }

    async fn fetch_pages<T: serde::de::DeserializeOwned>(
        &self,
        mut dispatch: Dispatch<'_>,
        deadline: &PrRequestDeadline,
        resource: &'static str,
    ) -> Result<Vec<T>, PrClientError> {
        let mut values = Vec::new();
        let mut continuation: Option<String> = None;
        let mut seen = HashSet::new();
        let base_query = dispatch.query.clone();
        for _ in 0..1024 {
            dispatch.query = base_query.clone();
            if let Some(token) = &continuation {
                dispatch
                    .query
                    .push(("continuationToken".to_string(), token.clone()));
            }
            let (page, header_token): (WirePage<T>, Option<String>) = self
                .http
                .read_with_continuation(&dispatch, deadline.clone())
                .await?;
            if let Some(count) = page.count
                && count != page.value.len() as u64
            {
                return Err(PrClientError::new(
                    PrClientErrorKind::UnexpectedResponse,
                    format!("{resource}: the page count does not match its contents"),
                ));
            }
            values.extend(page.value);
            let next_token = page
                .continuation_token
                .filter(|token| !token.is_empty())
                .or(header_token);
            match next_token {
                None => return Ok(values),
                Some(token) => {
                    if !seen.insert(token.clone()) {
                        return Err(PrClientError::new(
                            PrClientErrorKind::UnexpectedResponse,
                            format!("{resource}: the continuation token repeats"),
                        ));
                    }
                    continuation = Some(token);
                }
            }
        }
        Err(PrClientError::new(
            PrClientErrorKind::UnexpectedResponse,
            format!("{resource}: too many continuation pages"),
        ))
    }
}

#[derive(serde::Deserialize)]
#[serde(
    rename_all = "camelCase",
    bound(deserialize = "T: serde::Deserialize<'de>")
)]
struct WirePage<T> {
    #[serde(default)]
    value: Vec<T>,
    #[serde(default)]
    count: Option<u64>,
    #[serde(default)]
    continuation_token: Option<String>,
}

#[async_trait]
impl PullRequestClient for AzurePullRequestClient {
    fn api_version(&self) -> PrApiVersion {
        self.api
    }

    fn capabilities(&self) -> PrProfileCapabilities {
        self.capabilities
    }

    fn collection_base(&self) -> &str {
        &self.collection_base
    }

    fn deadline(&self) -> PrRequestDeadline {
        PrRequestDeadline::new(self.operation_budget)
    }

    async fn get_project(
        &self,
        project: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PullRequestProject, PrClientError> {
        let segment = text_segment(project, "project")?;
        let segments = vec!["_apis".to_string(), "projects".to_string(), segment];
        let dispatch = self.dispatch("get_project", Method::GET, segments, self.api.major_minor());
        let project: ProjectRef = self.http.read(&dispatch, deadline).await?;
        let id = guid(&project.id, "project id")?;
        if project.name.trim().is_empty() {
            return Err(PrClientError::new(
                PrClientErrorKind::UnexpectedResponse,
                "get_project: the response carries no project name",
            ));
        }
        Ok(PullRequestProject {
            id,
            name: project.name,
        })
    }

    async fn list_repositories(
        &self,
        project_id: &str,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestRepository>, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        let segments = vec![
            project_id.clone(),
            "_apis".to_string(),
            "git".to_string(),
            "repositories".to_string(),
        ];
        let dispatch = self.dispatch(
            "list_repositories",
            Method::GET,
            segments,
            self.api.major_minor(),
        );
        let records: Vec<RepositoryRecord> = self
            .fetch_pages(dispatch, &deadline, "list_repositories")
            .await?;
        let mut repositories = Vec::with_capacity(records.len());
        for record in records {
            let id = guid(&record.id, "repository id")?;
            if record.name.trim().is_empty() {
                return Err(PrClientError::new(
                    PrClientErrorKind::UnexpectedResponse,
                    "list_repositories: a repository carries no name",
                ));
            }
            let project = record.project;
            if !project.id.trim().is_empty() {
                let reported = guid(&project.id, "repository project id")?;
                if !reported.eq_ignore_ascii_case(&project_id) {
                    return Err(PrClientError::new(
                        PrClientErrorKind::UnexpectedResponse,
                        "list_repositories: a repository belongs to another project",
                    ));
                }
            }
            let project_name = if project.name.trim().is_empty() {
                String::new()
            } else {
                project.name
            };
            repositories.push(PullRequestRepository {
                id,
                name: record.name,
                project_id: project_id.clone(),
                project_name,
                default_branch: record
                    .default_branch
                    .filter(|branch| !branch.trim().is_empty()),
                web_url: record.web_url.filter(|url| !url.trim().is_empty()),
                remote_url: record.remote_url.filter(|url| !url.trim().is_empty()),
                is_fork: record.is_fork,
            });
        }
        Ok(repositories)
    }

    async fn list_refs(
        &self,
        project_id: &str,
        repository_id: &str,
        prefix: Option<&str>,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestBranch>, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        let repository_id = guid(repository_id, "repository_id")?;
        let prefix = prefix.unwrap_or("");
        if prefix.chars().any(char::is_control) {
            return Err(PrClientError::invalid_argument(
                "prefix must not contain control characters",
            ));
        }
        let segments = vec![
            project_id,
            "_apis".to_string(),
            "git".to_string(),
            "repositories".to_string(),
            repository_id,
            "refs".to_string(),
        ];
        let filter = format!("heads/{prefix}");
        let dispatch = self
            .dispatch("list_refs", Method::GET, segments, self.api.major_minor())
            .with_query(vec![("filter".to_string(), filter)]);
        let records: Vec<RefRecord> = self.fetch_pages(dispatch, &deadline, "list_refs").await?;
        let expected = format!("refs/heads/{prefix}");
        let mut branches = Vec::with_capacity(records.len());
        for record in records {
            if !record.name.starts_with("refs/heads/") || !record.name.starts_with(&expected) {
                continue;
            }
            if record.name.chars().any(char::is_control) || record.name.len() < "refs/heads/".len()
            {
                return Err(PrClientError::new(
                    PrClientErrorKind::UnexpectedResponse,
                    "list_refs: a branch name is malformed",
                ));
            }
            let object_id = object_id(&record.object_id)?;
            branches.push(PullRequestBranch {
                ref_name: record.name,
                object_id,
            });
        }
        Ok(branches)
    }

    async fn list_pull_requests(
        &self,
        project_id: &str,
        search: &PullRequestSearch,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequest>, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        if search.top == 0 || search.top > MAX_SEARCH_TOP {
            return Err(PrClientError::invalid_argument(format!(
                "top must be between 1 and {MAX_SEARCH_TOP}"
            )));
        }
        let mut segments = vec![project_id, "_apis".to_string(), "git".to_string()];
        match &search.repository_id {
            Some(repository_id) => {
                segments.push("repositories".to_string());
                segments.push(guid(repository_id, "repository_id")?);
                segments.push("pullrequests".to_string());
            }
            None => segments.push("pullrequests".to_string()),
        }
        let mut query = vec![
            (
                "searchCriteria.status".to_string(),
                search.status.as_str().to_string(),
            ),
            ("$skip".to_string(), search.skip.to_string()),
            ("$top".to_string(), search.top.to_string()),
        ];
        if let Some(creator_id) = &search.creator_id {
            query.push((
                "searchCriteria.creatorId".to_string(),
                guid(creator_id, "creator_id")?,
            ));
        }
        if let Some(reviewer_id) = &search.reviewer_id {
            query.push((
                "searchCriteria.reviewerId".to_string(),
                guid(reviewer_id, "reviewer_id")?,
            ));
        }
        for (name, value) in [
            ("searchCriteria.sourceRefName", &search.source_ref_name),
            ("searchCriteria.targetRefName", &search.target_ref_name),
        ] {
            if let Some(value) = value {
                query.push((name.to_string(), ref_name(value)?));
            }
        }
        let dispatch = self
            .dispatch(
                "list_pull_requests",
                Method::GET,
                segments,
                self.api.major_minor(),
            )
            .with_query(query);
        let page: WirePage<PullRequestRecord> = self.http.read(&dispatch, deadline).await?;
        page.value.into_iter().map(PullRequest::try_from).collect()
    }

    async fn get_pull_request(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<PullRequest, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        let repository_id = guid(repository_id, "repository_id")?;
        if pull_request_id <= 0 {
            return Err(PrClientError::invalid_argument(
                "pull_request_id must be positive",
            ));
        }
        let segments = vec![
            project_id,
            "_apis".to_string(),
            "git".to_string(),
            "repositories".to_string(),
            repository_id,
            "pullrequests".to_string(),
            pull_request_id.to_string(),
        ];
        let dispatch = self.dispatch(
            "get_pull_request",
            Method::GET,
            segments,
            self.api.major_minor(),
        );
        let record: PullRequestRecord = self.http.read(&dispatch, deadline).await?;
        let pull_request = PullRequest::try_from(record)?;
        if pull_request.id != pull_request_id {
            return Err(PrClientError::new(
                PrClientErrorKind::UnexpectedResponse,
                "get_pull_request: the response describes another pull request",
            ));
        }
        Ok(pull_request)
    }

    async fn create_pull_request(
        &self,
        project_id: &str,
        repository_id: &str,
        new: &NewPullRequest,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequest>, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        let repository_id = guid(repository_id, "repository_id")?;
        let source = ref_name(&new.source_ref_name)?;
        let target = ref_name(&new.target_ref_name)?;
        if new.title.trim().is_empty() {
            return Err(PrClientError::invalid_argument("title must not be blank")
                .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
        }
        let mut body = serde_json::json!({
            "sourceRefName": source,
            "targetRefName": target,
            "title": new.title,
            "isDraft": new.is_draft,
        });
        if let Some(description) = &new.description {
            body["description"] = serde_json::Value::String(description.clone());
        }
        let segments = vec![
            project_id,
            "_apis".to_string(),
            "git".to_string(),
            "repositories".to_string(),
            repository_id,
            "pullrequests".to_string(),
        ];
        let dispatch = self
            .dispatch(
                "create_pull_request",
                Method::POST,
                segments,
                self.api.major_minor(),
            )
            .with_json(body);
        let written: PrMutation<PullRequestRecord> = self.http.write(&dispatch, deadline).await?;
        Ok(match written {
            PrMutation::Applied(record) if record.pull_request_id > 0 => {
                match PullRequest::try_from(record) {
                    Ok(pull_request) => PrMutation::Applied(pull_request),
                    Err(_) => PrMutation::AppliedWithoutResult,
                }
            }
            _ => PrMutation::AppliedWithoutResult,
        })
    }

    async fn update_pull_request(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        patch: &PullRequestPatch,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequest>, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        let repository_id = guid(repository_id, "repository_id")?;
        if pull_request_id <= 0 {
            return Err(
                PrClientError::invalid_argument("pull_request_id must be positive")
                    .with_write_outcome(Some(PrWriteOutcome::NotApplied)),
            );
        }
        if patch.is_empty() {
            return Err(PrClientError::invalid_argument(
                "an update must change at least one field",
            )
            .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
        }
        let mut body = serde_json::Map::new();
        if let Some(title) = &patch.title {
            if title.trim().is_empty() {
                return Err(PrClientError::invalid_argument("title must not be blank")
                    .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
            }
            body.insert(
                "title".to_string(),
                serde_json::Value::String(title.clone()),
            );
        }
        if let Some(description) = &patch.description {
            body.insert(
                "description".to_string(),
                serde_json::Value::String(description.clone()),
            );
        }
        if let Some(target) = &patch.target_ref_name {
            body.insert(
                "targetRefName".to_string(),
                serde_json::Value::String(ref_name(target)?),
            );
        }
        if let Some(status) = &patch.status {
            // Completion has its own policy-checked operation. This port only
            // moves a pull request between active and abandoned.
            if status != "active" && status != "abandoned" {
                return Err(
                    PrClientError::invalid_argument("status must be active or abandoned")
                        .with_write_outcome(Some(PrWriteOutcome::NotApplied)),
                );
            }
            body.insert(
                "status".to_string(),
                serde_json::Value::String(status.clone()),
            );
        }
        if let Some(is_draft) = patch.is_draft {
            if !self.capabilities.draft_toggle {
                return Err(PrClientError::unsupported_operation(
                    "this API profile does not support draft toggling",
                )
                .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
            }
            body.insert("isDraft".to_string(), serde_json::Value::Bool(is_draft));
        }
        if let Some(auto_complete) = &patch.auto_complete {
            match auto_complete {
                Some(enable) => {
                    if !self.capabilities.auto_complete_enable {
                        return Err(PrClientError::unsupported_operation(
                            "this API profile does not support enabling auto-complete",
                        )
                        .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
                    }
                    let set_by_id = guid(&enable.set_by_id, "auto_complete_set_by")
                        .map_err(|err| err.with_write_outcome(Some(PrWriteOutcome::NotApplied)))?;
                    body.insert(
                        "autoCompleteSetBy".to_string(),
                        serde_json::json!({ "id": set_by_id }),
                    );
                    if let Some(options) = &enable.completion_options {
                        let mut opts = serde_json::Map::new();
                        opts.insert(
                            "mergeStrategy".to_string(),
                            serde_json::Value::String(options.merge_strategy.clone()),
                        );
                        if let Some(message) = &options.merge_commit_message {
                            opts.insert(
                                "mergeCommitMessage".to_string(),
                                serde_json::Value::String(message.clone()),
                            );
                        }
                        opts.insert(
                            "deleteSourceBranch".to_string(),
                            serde_json::Value::Bool(options.delete_source_branch),
                        );
                        opts.insert(
                            "transitionWorkItems".to_string(),
                            serde_json::Value::Bool(options.transition_work_items),
                        );
                        opts.insert(
                            "bypassPolicy".to_string(),
                            serde_json::Value::Bool(options.bypass_policy),
                        );
                        body.insert(
                            "completionOptions".to_string(),
                            serde_json::Value::Object(opts),
                        );
                    }
                }
                None => match self.capabilities.auto_complete_clear {
                    Some(AutoCompleteClearEncoding::NilGuid) => {
                        body.insert(
                            "autoCompleteSetBy".to_string(),
                            serde_json::json!({
                                "id": "00000000-0000-0000-0000-000000000000"
                            }),
                        );
                    }
                    None => {
                        return Err(PrClientError::unsupported_operation(
                            "this API profile has no verified auto-complete clear encoding",
                        )
                        .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
                    }
                },
            }
        }
        let segments = vec![
            project_id,
            "_apis".to_string(),
            "git".to_string(),
            "repositories".to_string(),
            repository_id,
            "pullrequests".to_string(),
            pull_request_id.to_string(),
        ];
        let dispatch = self
            .dispatch(
                "update_pull_request",
                Method::PATCH,
                segments,
                self.api.major_minor(),
            )
            .with_json(serde_json::Value::Object(body));
        let written: PrMutation<PullRequestRecord> = self.http.write(&dispatch, deadline).await?;
        Ok(match written {
            PrMutation::Applied(record) if record.pull_request_id > 0 => {
                match PullRequest::try_from(record) {
                    Ok(pull_request) => PrMutation::Applied(pull_request),
                    Err(_) => PrMutation::AppliedWithoutResult,
                }
            }
            _ => PrMutation::AppliedWithoutResult,
        })
    }

    async fn complete_pull_request(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        request: &CompletePullRequest,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequest>, PrClientError> {
        let project_id = guid(project_id, "project_id")
            .map_err(|err| err.with_write_outcome(Some(PrWriteOutcome::NotApplied)))?;
        let repository_id = guid(repository_id, "repository_id")
            .map_err(|err| err.with_write_outcome(Some(PrWriteOutcome::NotApplied)))?;
        if pull_request_id <= 0 {
            return Err(
                PrClientError::invalid_argument("pull_request_id must be positive")
                    .with_write_outcome(Some(PrWriteOutcome::NotApplied)),
            );
        }
        let expected_commit = request.expected_source_commit.trim();
        if expected_commit.len() != 40 || !expected_commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(PrClientError::invalid_argument(
                "expected_source_commit must be a 40-character hexadecimal SHA-1",
            )
            .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
        }
        let opts = &request.completion_options;
        if opts.delete_source_branch || opts.transition_work_items || opts.bypass_policy {
            return Err(PrClientError::invalid_argument(
                "branch deletion, WorkItem transitions, and policy bypass must remain disabled",
            )
            .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
        }
        let mut completion_options = serde_json::Map::new();
        completion_options.insert(
            "mergeStrategy".to_string(),
            serde_json::Value::String(opts.merge_strategy.clone()),
        );
        if let Some(message) = &opts.merge_commit_message {
            completion_options.insert(
                "mergeCommitMessage".to_string(),
                serde_json::Value::String(message.clone()),
            );
        }
        completion_options.insert(
            "deleteSourceBranch".to_string(),
            serde_json::Value::Bool(false),
        );
        completion_options.insert(
            "transitionWorkItems".to_string(),
            serde_json::Value::Bool(false),
        );
        completion_options.insert("bypassPolicy".to_string(), serde_json::Value::Bool(false));

        let body = serde_json::json!({
            "status": "completed",
            "lastMergeSourceCommit": {
                "commitId": expected_commit.to_ascii_lowercase()
            },
            "completionOptions": serde_json::Value::Object(completion_options),
        });
        let segments = vec![
            project_id,
            "_apis".to_string(),
            "git".to_string(),
            "repositories".to_string(),
            repository_id,
            "pullrequests".to_string(),
            pull_request_id.to_string(),
        ];
        let dispatch = self
            .dispatch(
                "complete_pull_request",
                Method::PATCH,
                segments,
                self.api.major_minor(),
            )
            .with_json(body);
        let written: PrMutation<PullRequestRecord> = self.http.write(&dispatch, deadline).await?;
        Ok(match written {
            PrMutation::Applied(record) if record.pull_request_id > 0 => {
                match PullRequest::try_from(record) {
                    Ok(pull_request) => PrMutation::Applied(pull_request),
                    Err(_) => PrMutation::AppliedWithoutResult,
                }
            }
            _ => PrMutation::AppliedWithoutResult,
        })
    }

    async fn list_pull_request_threads(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestThread>, PrClientError> {
        let segments = threads_segments(project_id, repository_id, pull_request_id)?;
        let dispatch = self.dispatch(
            "list_pull_request_threads",
            Method::GET,
            segments,
            self.api.major_minor(),
        );
        let records: Vec<ThreadRecord> = self
            .fetch_pages(dispatch, &deadline, "list_pull_request_threads")
            .await?;
        records
            .into_iter()
            .map(PullRequestThread::try_from)
            .collect()
    }

    async fn get_pull_request_thread(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        thread_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<PullRequestThread, PrClientError> {
        if thread_id <= 0 {
            return Err(PrClientError::invalid_argument(
                "thread_id must be positive",
            ));
        }
        let mut segments = threads_segments(project_id, repository_id, pull_request_id)?;
        segments.push(thread_id.to_string());
        let dispatch = self.dispatch(
            "get_pull_request_thread",
            Method::GET,
            segments,
            self.api.major_minor(),
        );
        let record: ThreadRecord = self.http.read(&dispatch, deadline).await?;
        let thread = PullRequestThread::try_from(record)?;
        if thread.id != thread_id {
            return Err(PrClientError::new(
                PrClientErrorKind::UnexpectedResponse,
                "get_pull_request_thread: the response describes another thread",
            ));
        }
        Ok(thread)
    }

    async fn create_pull_request_thread(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        content: &str,
        anchor: Option<&NewThreadAnchor>,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequestThread>, PrClientError> {
        if content.trim().is_empty() {
            return Err(PrClientError::invalid_argument("content must not be blank")
                .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
        }
        if content
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err(PrClientError::invalid_argument(
                "content must not contain control characters other than line breaks and tabs",
            )
            .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
        }
        let segments = threads_segments(project_id, repository_id, pull_request_id)?;
        // A general thread has no threadContext; an inline thread carries
        // threadContext and pullRequestThreadContext. The root comment has
        // parentCommentId 0 and is a text comment.
        let mut body = serde_json::json!({
            "comments": [{
                "parentCommentId": 0,
                "content": content,
                "commentType": "text"
            }],
            "status": "active"
        });
        if let Some(anchor) = anchor {
            let (thread_context, pull_request_thread_context) = anchor_wire_payload(anchor)?;
            body["threadContext"] = thread_context;
            body["pullRequestThreadContext"] = pull_request_thread_context;
        }
        let dispatch = self
            .dispatch(
                "create_pull_request_thread",
                Method::POST,
                segments,
                self.api.major_minor(),
            )
            .with_json(body);
        let written: PrMutation<ThreadRecord> = self.http.write(&dispatch, deadline).await?;
        Ok(match written {
            PrMutation::Applied(record) if record.id > 0 => {
                match PullRequestThread::try_from(record) {
                    Ok(thread) => PrMutation::Applied(thread),
                    Err(_) => PrMutation::AppliedWithoutResult,
                }
            }
            _ => PrMutation::AppliedWithoutResult,
        })
    }

    async fn list_pull_request_commits(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestCommit>, PrClientError> {
        let mut segments = pull_request_segments(project_id, repository_id, pull_request_id)?;
        segments.push("commits".to_string());
        let dispatch = self.dispatch(
            "list_pull_request_commits",
            Method::GET,
            segments,
            self.api.major_minor(),
        );
        let records: Vec<CommitRecord> = self
            .fetch_pages(dispatch, &deadline, "list_pull_request_commits")
            .await?;
        Ok(records.into_iter().map(Into::into).collect())
    }

    async fn list_pull_request_iterations(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestIteration>, PrClientError> {
        let mut segments = pull_request_segments(project_id, repository_id, pull_request_id)?;
        segments.push("iterations".to_string());
        let dispatch = self.dispatch(
            "list_pull_request_iterations",
            Method::GET,
            segments,
            self.api.major_minor(),
        );
        let records: Vec<IterationRecord> = self
            .fetch_pages(dispatch, &deadline, "list_pull_request_iterations")
            .await?;
        Ok(records.into_iter().map(Into::into).collect())
    }

    async fn list_pull_request_changes(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        iteration: u32,
        compare_to: u32,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestChange>, PrClientError> {
        if iteration == 0 {
            return Err(PrClientError::invalid_argument(
                "iteration must be positive",
            ));
        }
        if compare_to >= iteration {
            return Err(PrClientError::invalid_argument(
                "compare_to must be an earlier iteration than iteration",
            ));
        }
        let mut skip = 0u32;
        let mut top = 100u32;
        let mut seen = HashSet::new();
        let mut changes = Vec::new();
        for _ in 0..1024 {
            if !seen.insert((skip, top)) {
                return Err(PrClientError::new(
                    PrClientErrorKind::UnexpectedResponse,
                    "list_pull_request_changes: the page cursor repeats",
                ));
            }
            let mut segments = pull_request_segments(project_id, repository_id, pull_request_id)?;
            segments.push("iterations".to_string());
            segments.push(iteration.to_string());
            segments.push("changes".to_string());
            let dispatch = self
                .dispatch(
                    "list_pull_request_changes",
                    Method::GET,
                    segments,
                    self.api.major_minor(),
                )
                .with_query(vec![
                    ("$skip".to_string(), skip.to_string()),
                    ("$top".to_string(), top.to_string()),
                    ("$compareTo".to_string(), compare_to.to_string()),
                ]);
            let page: ChangePageRecord = self.http.read(&dispatch, deadline.clone()).await?;
            changes.extend(page.change_entries.into_iter().map(into_change));
            match (page.next_skip, page.next_top) {
                (Some(next_skip), Some(next_top)) => {
                    if next_skip == 0 && next_top == 0 {
                        return Ok(changes);
                    }
                    let advances = next_skip > skip || (next_skip == skip && next_top > top);
                    if !advances || next_top == 0 {
                        return Err(PrClientError::new(
                            PrClientErrorKind::UnexpectedResponse,
                            "list_pull_request_changes: the page cursor does not advance",
                        ));
                    }
                    skip = next_skip;
                    top = next_top;
                }
                (None, None) | (Some(0), None) | (None, Some(0)) => return Ok(changes),
                (Some(_), None) | (None, Some(_)) => {
                    return Err(PrClientError::new(
                        PrClientErrorKind::UnexpectedResponse,
                        "list_pull_request_changes: the page cursor is incomplete",
                    ));
                }
            }
        }
        Err(PrClientError::new(
            PrClientErrorKind::UnexpectedResponse,
            "list_pull_request_changes: too many pages",
        ))
    }

    async fn get_item_content(
        &self,
        project_id: &str,
        repository_id: &str,
        path: &str,
        commit_id: &str,
        max_bytes: usize,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<u8>, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        let repository_id = guid(repository_id, "repository_id")?;
        if path.trim().is_empty() || path.chars().any(char::is_control) {
            return Err(PrClientError::invalid_argument(
                "item path must be non-empty without control characters",
            ));
        }
        let commit_id = sha1_hex(commit_id, "commit_id")?;
        let segments = vec![
            project_id,
            "_apis".to_string(),
            "git".to_string(),
            "repositories".to_string(),
            repository_id,
            "items".to_string(),
        ];
        let dispatch = self
            .dispatch(
                "get_item_content",
                Method::GET,
                segments,
                self.api.major_minor(),
            )
            .with_query(vec![
                ("path".to_string(), path.to_string()),
                ("versionDescriptor.version".to_string(), commit_id),
                (
                    "versionDescriptor.versionType".to_string(),
                    "commit".to_string(),
                ),
                ("$format".to_string(), "octetStream".to_string()),
            ])
            .accept_bytes()
            .with_max_bytes(max_bytes);
        self.http.read_bytes(&dispatch, deadline).await
    }

    async fn update_pull_request_thread(
        &self,
        target: &ThreadTarget<'_>,
        status: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequestThread>, PrClientError> {
        if !matches!(
            status,
            "active" | "fixed" | "wontFix" | "closed" | "byDesign" | "pending"
        ) {
            return Err(PrClientError::invalid_argument(
                "status must be one of active, fixed, wontFix, closed, byDesign or pending",
            )
            .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
        }
        if target.thread_id <= 0 {
            return Err(PrClientError::invalid_argument(
                "thread_id must be positive",
            ));
        }
        let mut segments = threads_segments(
            target.project_id,
            target.repository_id,
            target.pull_request_id,
        )?;
        segments.push(target.thread_id.to_string());
        let dispatch = self
            .dispatch(
                "update_pull_request_thread",
                Method::PATCH,
                segments,
                self.api.major_minor(),
            )
            .with_json(serde_json::json!({"status": status}));
        let written: PrMutation<ThreadRecord> = self.http.write(&dispatch, deadline).await?;
        Ok(match written {
            PrMutation::Applied(record) if record.id > 0 => {
                match PullRequestThread::try_from(record) {
                    Ok(thread) => PrMutation::Applied(thread),
                    Err(_) => PrMutation::AppliedWithoutResult,
                }
            }
            _ => PrMutation::AppliedWithoutResult,
        })
    }

    async fn authenticated_user(
        &self,
        deadline: PrRequestDeadline,
    ) -> Result<IdentityId, PrClientError> {
        let dispatch = self.dispatch(
            "authenticated_user",
            Method::GET,
            vec!["_apis".to_string(), "connectionData".to_string()],
            self.api.connection_data(),
        );
        let record: ConnectionDataRecord = self.http.read(&dispatch, deadline).await?;
        identity::identity_from_connection_data(record)
    }

    async fn reply_pull_request_comment(
        &self,
        target: &CommentTarget<'_>,
        parent_comment_id: i64,
        content: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequestComment>, PrClientError> {
        valid_comment_text(content)?;
        if parent_comment_id <= 0 {
            return Err(
                PrClientError::invalid_argument("parent_comment_id must be positive")
                    .with_write_outcome(Some(PrWriteOutcome::NotApplied)),
            );
        }
        let segments = comment_segments(target, None)?;
        let body = serde_json::json!({
            "parentCommentId": parent_comment_id,
            "content": content,
            "commentType": "text"
        });
        let dispatch = self
            .dispatch(
                "reply_pull_request_comment",
                Method::POST,
                segments,
                self.api.major_minor(),
            )
            .with_json(body);
        let written: PrMutation<CommentRecord> = self.http.write(&dispatch, deadline).await?;
        Ok(written_comment(written))
    }

    async fn update_pull_request_comment(
        &self,
        target: &CommentTarget<'_>,
        comment_id: i64,
        content: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequestComment>, PrClientError> {
        valid_comment_text(content)?;
        let segments = comment_segments(target, Some(comment_id))?;
        let body = serde_json::json!({"content": content});
        let dispatch = self
            .dispatch(
                "update_pull_request_comment",
                Method::PATCH,
                segments,
                self.api.major_minor(),
            )
            .with_json(body);
        let written: PrMutation<CommentRecord> = self.http.write(&dispatch, deadline).await?;
        Ok(written_comment(written))
    }

    async fn delete_pull_request_comment(
        &self,
        target: &CommentTarget<'_>,
        comment_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<()>, PrClientError> {
        let segments = comment_segments(target, Some(comment_id))?;
        let dispatch = self.dispatch(
            "delete_pull_request_comment",
            Method::DELETE,
            segments,
            self.api.major_minor(),
        );
        self.http.write_no_content(&dispatch, deadline).await?;
        Ok(PrMutation::Applied(()))
    }

    async fn list_pull_request_reviewers(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestReviewer>, PrClientError> {
        let segments = reviewers_segments(project_id, repository_id, pull_request_id, None)?;
        let dispatch = self.dispatch(
            "list_pull_request_reviewers",
            Method::GET,
            segments,
            self.api.major_minor(),
        );
        let records: Vec<models::ReviewerRecord> = self
            .fetch_pages(dispatch, &deadline, "list_pull_request_reviewers")
            .await?;
        Ok(records
            .into_iter()
            .filter(|reviewer| !reviewer.id.trim().is_empty())
            .map(into_reviewer)
            .collect())
    }

    async fn upsert_pull_request_reviewer(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        reviewer_id: &str,
        vote: i64,
        is_required: Option<bool>,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<PullRequestReviewer>, PrClientError> {
        let segments = reviewers_segments(
            project_id,
            repository_id,
            pull_request_id,
            Some(reviewer_id),
        )?;
        let mut body = serde_json::json!({ "vote": vote });
        if let Some(required) = is_required {
            body["isRequired"] = serde_json::json!(required);
        }
        let dispatch = self
            .dispatch(
                "upsert_pull_request_reviewer",
                Method::PUT,
                segments,
                self.api.major_minor(),
            )
            .with_json(body);
        let written: PrMutation<models::ReviewerRecord> =
            self.http.write(&dispatch, deadline).await?;
        Ok(match written {
            PrMutation::Applied(record) if !record.id.trim().is_empty() => {
                PrMutation::Applied(into_reviewer(record))
            }
            PrMutation::Applied(_) | PrMutation::AppliedWithoutResult => {
                PrMutation::AppliedWithoutResult
            }
        })
    }

    async fn delete_pull_request_reviewer(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        reviewer_id: &str,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<()>, PrClientError> {
        let segments = reviewers_segments(
            project_id,
            repository_id,
            pull_request_id,
            Some(reviewer_id),
        )?;
        let dispatch = self.dispatch(
            "delete_pull_request_reviewer",
            Method::DELETE,
            segments,
            self.api.major_minor(),
        );
        self.http.write_no_content(&dispatch, deadline).await?;
        Ok(PrMutation::Applied(()))
    }

    async fn list_pull_request_work_items(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestWorkItemRef>, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        let repository_id = guid(repository_id, "repository_id")?;
        if pull_request_id <= 0 {
            return Err(PrClientError::invalid_argument(
                "pull_request_id must be positive",
            ));
        }
        let segments = vec![
            project_id,
            "_apis".to_string(),
            "git".to_string(),
            "repositories".to_string(),
            repository_id,
            "pullRequests".to_string(),
            pull_request_id.to_string(),
            "workitems".to_string(),
        ];
        let dispatch = self.dispatch(
            "list_pull_request_work_items",
            Method::GET,
            segments,
            self.api.major_minor(),
        );
        let records: Vec<models::WorkItemRefRecord> = self
            .fetch_pages(dispatch, &deadline, "list_pull_request_work_items")
            .await?;
        Ok(records
            .into_iter()
            .map(|item| PullRequestWorkItemRef {
                id: item.id,
                url: item.url,
            })
            .collect())
    }

    async fn list_pull_request_statuses(
        &self,
        project_id: &str,
        repository_id: &str,
        pull_request_id: i64,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PullRequestStatus>, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        let repository_id = guid(repository_id, "repository_id")?;
        if pull_request_id <= 0 {
            return Err(PrClientError::invalid_argument(
                "pull_request_id must be positive",
            ));
        }
        let segments = vec![
            project_id,
            "_apis".to_string(),
            "git".to_string(),
            "repositories".to_string(),
            repository_id,
            "pullRequests".to_string(),
            pull_request_id.to_string(),
            "statuses".to_string(),
        ];
        let dispatch = self.dispatch(
            "list_pull_request_statuses",
            Method::GET,
            segments,
            self.api.pull_request_statuses(),
        );
        let records: Vec<models::StatusRecord> = self
            .fetch_pages(dispatch, &deadline, "list_pull_request_statuses")
            .await?;
        Ok(records
            .into_iter()
            .map(|record| {
                let (name, genre) = record
                    .context
                    .map(|ctx| (ctx.name, ctx.genre))
                    .unwrap_or((None, None));
                PullRequestStatus {
                    id: record.id,
                    state: record.state,
                    description: record.description,
                    name,
                    genre,
                    iteration_id: record.iteration_id,
                    target_url: record.target_url,
                }
            })
            .collect())
    }

    async fn list_policy_evaluations(
        &self,
        project_id: &str,
        artifact_id: &str,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<PolicyEvaluation>, PrClientError> {
        let project_id = guid(project_id, "project_id")?;
        if artifact_id.trim().is_empty() {
            return Err(PrClientError::invalid_argument(
                "artifact_id must not be blank",
            ));
        }
        let segments = vec![
            project_id,
            "_apis".to_string(),
            "policy".to_string(),
            "evaluations".to_string(),
        ];
        let dispatch = self
            .dispatch(
                "list_policy_evaluations",
                Method::GET,
                segments,
                self.api.policy_evaluations(),
            )
            .with_query(vec![("artifactId".to_string(), artifact_id.to_string())]);
        let records: Vec<models::PolicyEvalRecord> = self
            .fetch_pages(dispatch, &deadline, "list_policy_evaluations")
            .await?;
        Ok(records.into_iter().map(into_policy_evaluation).collect())
    }
}

fn into_policy_evaluation(record: models::PolicyEvalRecord) -> PolicyEvaluation {
    let config = record.configuration;
    let configuration_id = record.configuration_id.or_else(|| {
        config.as_ref().and_then(|cfg| {
            cfg.id.as_ref().and_then(|id| {
                id.as_str()
                    .map(str::to_string)
                    .or_else(|| id.as_i64().map(|n| n.to_string()))
                    .or_else(|| id.as_u64().map(|n| n.to_string()))
            })
        })
    });
    let policy_type_id = record.policy_type_id.or_else(|| {
        config
            .as_ref()
            .and_then(|cfg| cfg.policy_type.as_ref())
            .and_then(|t| t.id.clone())
    });
    let policy_type_name = record.policy_type_name.or_else(|| {
        config
            .as_ref()
            .and_then(|cfg| cfg.policy_type.as_ref())
            .and_then(|t| t.display_name.clone())
    });
    let is_enabled = record
        .is_enabled
        .or_else(|| config.as_ref().and_then(|cfg| cfg.is_enabled));
    let is_blocking = record
        .is_blocking
        .or_else(|| config.as_ref().and_then(|cfg| cfg.is_blocking));
    let settings = config.and_then(|cfg| cfg.settings);
    let details_url = record.details_url.or_else(|| {
        record
            .links
            .as_ref()
            .and_then(|links| links.get("self"))
            .and_then(|entry| entry.get("href"))
            .and_then(|href| href.as_str())
            .map(str::to_string)
    });
    let evaluation_id = record.evaluation_id.or(record.id).unwrap_or_default();

    PolicyEvaluation {
        evaluation_id,
        configuration_id,
        policy_type_id,
        policy_type_name,
        status: record.status,
        is_enabled,
        is_blocking,
        details_url,
        context: record.context,
        settings,
    }
}

fn reviewers_segments(
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
    reviewer_id: Option<&str>,
) -> Result<Vec<String>, PrClientError> {
    let project_id = guid(project_id, "project_id")?;
    let repository_id = guid(repository_id, "repository_id")?;
    if pull_request_id <= 0 {
        return Err(PrClientError::invalid_argument(
            "pull_request_id must be positive",
        ));
    }
    let mut segments = vec![
        project_id,
        "_apis".to_string(),
        "git".to_string(),
        "repositories".to_string(),
        repository_id,
        "pullRequests".to_string(),
        pull_request_id.to_string(),
        "reviewers".to_string(),
    ];
    if let Some(reviewer_id) = reviewer_id {
        segments.push(guid(reviewer_id, "reviewer_id")?);
    }
    Ok(segments)
}

fn into_reviewer(reviewer: models::ReviewerRecord) -> PullRequestReviewer {
    let mut voted_for: Vec<PullRequestIdentity> = reviewer
        .voted_for
        .unwrap_or_default()
        .into_iter()
        .filter(|identity| !identity.id.trim().is_empty())
        .map(PullRequestIdentity::from)
        .collect();
    if let Some(container) = reviewer.container
        && !container.id.trim().is_empty()
        && !voted_for
            .iter()
            .any(|item| item.id.eq_ignore_ascii_case(&container.id))
    {
        voted_for.push(PullRequestIdentity::from(container));
    }
    PullRequestReviewer {
        identity: PullRequestIdentity {
            id: reviewer.id,
            display_name: reviewer.display_name,
            unique_name: reviewer.unique_name,
        },
        vote: reviewer.vote,
        is_required: reviewer.is_required,
        is_container: reviewer.is_container,
        has_declined: reviewer.has_declined,
        voted_for,
    }
}

fn valid_comment_text(content: &str) -> Result<(), PrClientError> {
    if content.trim().is_empty() {
        return Err(PrClientError::invalid_argument("content must not be blank")
            .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
    }
    if content
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(PrClientError::invalid_argument(
            "content must not contain control characters other than line breaks and tabs",
        )
        .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
    }
    Ok(())
}

fn comment_segments(
    target: &CommentTarget<'_>,
    comment_id: Option<i64>,
) -> Result<Vec<String>, PrClientError> {
    if target.thread_id <= 0 {
        return Err(PrClientError::invalid_argument(
            "thread_id must be positive",
        ));
    }
    let mut segments = threads_segments(
        target.project_id,
        target.repository_id,
        target.pull_request_id,
    )?;
    segments.push(target.thread_id.to_string());
    segments.push("comments".to_string());
    if let Some(comment_id) = comment_id {
        if comment_id <= 0 {
            return Err(PrClientError::invalid_argument(
                "comment_id must be positive",
            ));
        }
        segments.push(comment_id.to_string());
    }
    Ok(segments)
}

fn written_comment(written: PrMutation<CommentRecord>) -> PrMutation<PullRequestComment> {
    match written {
        PrMutation::Applied(record) if record.id > 0 => PrMutation::Applied(record.into()),
        _ => PrMutation::AppliedWithoutResult,
    }
}

fn pull_request_segments(
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
) -> Result<Vec<String>, PrClientError> {
    if pull_request_id <= 0 {
        return Err(PrClientError::invalid_argument(
            "pull_request_id must be positive",
        ));
    }
    Ok(vec![
        guid(project_id, "project_id")?,
        "_apis".to_string(),
        "git".to_string(),
        "repositories".to_string(),
        guid(repository_id, "repository_id")?,
        "pullRequests".to_string(),
        pull_request_id.to_string(),
    ])
}

fn threads_segments(
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
) -> Result<Vec<String>, PrClientError> {
    let mut segments = pull_request_segments(project_id, repository_id, pull_request_id)?;
    segments.push("threads".to_string());
    Ok(segments)
}

fn anchor_wire_payload(
    anchor: &NewThreadAnchor,
) -> Result<(serde_json::Value, serde_json::Value), PrClientError> {
    let reject = |message: &'static str| {
        PrClientError::invalid_argument(message)
            .with_write_outcome(Some(PrWriteOutcome::NotApplied))
    };
    if anchor.iteration == 0
        || anchor.compare_to >= anchor.iteration
        || anchor.change_tracking_id == 0
        || anchor.file_path.trim().is_empty()
        || anchor.file_path.chars().any(char::is_control)
        || anchor.start_line == 0
        || anchor.start_offset == 0
        || anchor.end_line == 0
        || anchor.end_offset == 0
        || anchor.end_line < anchor.start_line
        || (anchor.end_line == anchor.start_line && anchor.end_offset < anchor.start_offset)
    {
        return Err(reject("inline thread anchor is invalid"));
    }
    let start = serde_json::json!({
        "line": anchor.start_line,
        "offset": anchor.start_offset,
    });
    let end = serde_json::json!({
        "line": anchor.end_line,
        "offset": anchor.end_offset,
    });
    let thread_context = match anchor.side {
        NewThreadAnchorSide::Left => serde_json::json!({
            "filePath": anchor.file_path,
            "leftFileStart": start,
            "leftFileEnd": end,
        }),
        NewThreadAnchorSide::Right => serde_json::json!({
            "filePath": anchor.file_path,
            "rightFileStart": start,
            "rightFileEnd": end,
        }),
    };
    let first_comparing_iteration = if anchor.compare_to == 0 {
        anchor.iteration
    } else {
        anchor.compare_to
    };
    let pull_request_thread_context = serde_json::json!({
        "changeTrackingId": anchor.change_tracking_id,
        "iterationContext": {
            "firstComparingIteration": first_comparing_iteration,
            "secondComparingIteration": anchor.iteration,
        }
    });
    Ok((thread_context, pull_request_thread_context))
}

fn into_change(entry: ChangeEntryRecord) -> PullRequestChange {
    let change_type = entry.change_type.as_deref().map(str::to_ascii_lowercase);
    let is_delete = change_type
        .as_deref()
        .is_some_and(|value| value.split(',').any(|part| part.trim() == "delete"));
    let item = entry.item;
    let item_path = item.as_ref().and_then(|item| item.path.clone());
    let item_object = item.as_ref().and_then(|item| item.object_id.clone());
    let item_original_object = item
        .as_ref()
        .and_then(|item| item.original_object_id.clone());
    let git_object_type = item
        .as_ref()
        .and_then(|item| item.git_object_type.as_deref())
        .map(str::to_ascii_lowercase);
    let is_folder = item
        .as_ref()
        .and_then(|item| item.is_folder)
        .unwrap_or(false);
    let new_path = if is_delete {
        None
    } else {
        entry.target_server_item.or_else(|| item_path.clone())
    };
    let old_path = entry
        .source_server_item
        .or(entry.original_path)
        .or(if is_delete { item_path } else { None });
    let new_object_id = if is_delete { None } else { item_object.clone() };
    let old_object_id = entry
        .original_object_id
        .or(item_original_object)
        .or(if is_delete { item_object } else { None });
    PullRequestChange {
        change_tracking_id: entry.change_tracking_id.or(entry.change_id).unwrap_or(0),
        change_type,
        old_path,
        new_path,
        old_object_id,
        new_object_id,
        git_object_type,
        is_folder,
    }
}

fn sha1_hex(value: &str, field: &'static str) -> Result<String, PrClientError> {
    if value.len() != 40 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(PrClientError::invalid_argument(format!(
            "{field} must be a 40-character hexadecimal SHA-1"
        )));
    }
    Ok(value.to_ascii_lowercase())
}

#[async_trait]
impl PullRequestLinks for AzurePullRequestClient {
    async fn read(
        &self,
        project_id: &str,
        id: i32,
        deadline: PrRequestDeadline,
    ) -> Result<RelationSnapshot, PrClientError> {
        let segments = wit_work_item_segments(project_id, id)?;
        let dispatch = self
            .dispatch(
                "read_work_item_relations",
                Method::GET,
                segments,
                self.api.major_minor(),
            )
            .with_query(vec![("$expand".to_string(), "relations".to_string())]);
        let raw: models::RelationSnapshot = self.http.read(&dispatch, deadline).await?;
        let observed_id = i32::try_from(raw.id)
            .ok()
            .filter(|v| *v > 0)
            .ok_or_else(|| {
                PrClientError::new(
                    PrClientErrorKind::UnexpectedResponse,
                    "work item snapshot carries no positive id",
                )
            })?;
        if observed_id != id {
            return Err(PrClientError::new(
                PrClientErrorKind::UnexpectedResponse,
                "work item snapshot id does not match the requested work item",
            ));
        }
        let rev = i32::try_from(raw.rev)
            .ok()
            .filter(|v| *v > 0)
            .ok_or_else(|| {
                PrClientError::new(
                    PrClientErrorKind::UnexpectedResponse,
                    "work item snapshot carries no positive revision",
                )
            })?;
        let team_project = raw
            .fields
            .as_ref()
            .and_then(|fields| fields.get("System.TeamProject"))
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let relations = raw
            .relations
            .into_iter()
            .map(|rel| {
                let name = rel
                    .attributes
                    .as_ref()
                    .and_then(|attrs| attrs.get("name"))
                    .and_then(|value| value.as_str())
                    .map(str::to_string);
                WorkItemRelation {
                    rel: rel.rel,
                    url: rel.url,
                    name,
                }
            })
            .collect();
        Ok(RelationSnapshot {
            id: observed_id,
            rev,
            team_project,
            relations,
        })
    }

    async fn patch(
        &self,
        project_id: &str,
        id: i32,
        rev: i32,
        edit: &ArtifactEdit,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<i32>, PrClientError> {
        let segments = wit_work_item_segments(project_id, id)?;
        if rev <= 0 {
            return Err(PrClientError::invalid_argument("rev must be positive")
                .with_write_outcome(Some(PrWriteOutcome::NotApplied)));
        }
        let op = match edit {
            ArtifactEdit::Add { url, comment } => {
                if url.trim().is_empty() {
                    return Err(
                        PrClientError::invalid_argument("artifact url must not be blank")
                            .with_write_outcome(Some(PrWriteOutcome::NotApplied)),
                    );
                }
                let mut attributes = serde_json::json!({ "name": "Pull Request" });
                if let Some(comment) = comment
                    && !comment.trim().is_empty()
                {
                    attributes["comment"] = serde_json::json!(comment);
                }
                serde_json::json!({
                    "op": "add",
                    "path": "/relations/-",
                    "value": {
                        "rel": "ArtifactLink",
                        "url": url,
                        "attributes": attributes
                    }
                })
            }
            ArtifactEdit::Remove { index } => serde_json::json!({
                "op": "remove",
                "path": format!("/relations/{index}")
            }),
        };
        let patch_doc = serde_json::json!([
            { "op": "test", "path": "/rev", "value": rev },
            op
        ]);
        let dispatch = self
            .dispatch(
                "patch_work_item_relations",
                Method::PATCH,
                segments,
                self.api.major_minor(),
            )
            .with_json_patch(patch_doc);
        let written: PrMutation<models::RelationSnapshot> =
            self.http.write(&dispatch, deadline).await?;
        Ok(match written {
            PrMutation::Applied(snapshot) if snapshot.rev > 0 => {
                match i32::try_from(snapshot.rev) {
                    Ok(new_rev) => PrMutation::Applied(new_rev),
                    Err(_) => PrMutation::AppliedWithoutResult,
                }
            }
            PrMutation::Applied(_) | PrMutation::AppliedWithoutResult => {
                PrMutation::AppliedWithoutResult
            }
        })
    }
}

fn wit_work_item_segments(project_id: &str, id: i32) -> Result<Vec<String>, PrClientError> {
    let project_id = guid(project_id, "project_id")?;
    if id <= 0 {
        return Err(PrClientError::invalid_argument(
            "work_item_id must be positive",
        ));
    }
    Ok(vec![
        project_id,
        "_apis".to_string(),
        "wit".to_string(),
        "workitems".to_string(),
        id.to_string(),
    ])
}

/// Largest `$top` the adapter sends: one page of 100 plus a lookahead item.
const MAX_SEARCH_TOP: u32 = 101;

fn ref_name(value: &str) -> Result<String, PrClientError> {
    let trimmed = value.trim();
    if !trimmed.starts_with("refs/heads/")
        || trimmed.len() <= "refs/heads/".len()
        || trimmed.chars().any(char::is_control)
    {
        return Err(PrClientError::invalid_argument(
            "a ref filter must be a full refs/heads/ name",
        ));
    }
    Ok(trimmed.to_string())
}

fn collection_base(
    endpoint: &Url,
    organization: Option<&str>,
    has_collection: bool,
) -> Result<Url, PrClientError> {
    let has_organization_segment = organization.is_some_and(|organization| {
        endpoint
            .path_segments()
            .and_then(|mut segments| segments.next())
            .is_some_and(|segment| segment.eq_ignore_ascii_case(organization.trim()))
    });
    let organization_is_in_legacy_host = endpoint
        .host_str()
        .is_some_and(|host| host.to_ascii_lowercase().ends_with(".visualstudio.com"));
    let mut base = endpoint.clone();
    {
        let mut segments = base.path_segments_mut().map_err(|_| {
            PrClientError::new(
                PrClientErrorKind::ConfigurationError,
                "the pull request endpoint cannot accept path segments",
            )
        })?;
        segments.pop_if_empty();
        if !has_collection
            && !has_organization_segment
            && !organization_is_in_legacy_host
            && let Some(organization) = organization
            && !organization.trim().is_empty()
        {
            segments.push(organization.trim());
        }
    }
    Ok(base)
}

fn text_segment(value: &str, field: &'static str) -> Result<String, PrClientError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(PrClientError::invalid_argument(format!(
            "{field} must be a non-empty name or ID"
        )));
    }
    Ok(trimmed.to_string())
}

fn guid(value: &str, field: &'static str) -> Result<String, PrClientError> {
    let trimmed = value.trim();
    if !is_guid(trimmed) || is_nil_guid(trimmed) {
        return Err(PrClientError::invalid_argument(format!(
            "{field} must be a non-nil GUID"
        )));
    }
    Ok(trimmed.to_ascii_lowercase())
}

fn is_guid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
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

fn is_nil_guid(value: &str) -> bool {
    value.bytes().all(|byte| byte == b'-' || byte == b'0')
}

fn object_id(value: &str) -> Result<String, PrClientError> {
    if value.len() != 40 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(PrClientError::new(
            PrClientErrorKind::UnexpectedResponse,
            "list_refs: a branch carries no full SHA-1 object ID",
        ));
    }
    Ok(value.to_ascii_lowercase())
}

/// Build an operation deadline from the configured budget.
pub fn deadline_with_budget(seconds: u64) -> PrRequestDeadline {
    PrRequestDeadline::new(Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_debug_is_redacted() {
        let token = PersonalAccessToken::new("super-secret");
        assert_eq!(format!("{token:?}"), "PersonalAccessToken([REDACTED])");
        assert!(!format!("{token:?}").contains("super-secret"));
    }

    #[test]
    fn invalid_guid_and_object_id_are_rejected() {
        assert!(guid("not-a-guid", "project").is_err());
        assert!(guid("00000000-0000-0000-0000-000000000000", "project").is_err());
        assert!(object_id("abc").is_err());
        assert!(object_id(&"A".repeat(40)).is_ok());
    }

    #[tokio::test]
    async fn update_rejects_completion_status_before_dispatch() {
        let project = "10000000-0000-4000-8000-000000000001";
        let repository = "10000000-0000-4000-8000-000000000002";
        let client = AzurePullRequestClient::new(PullRequestClientConfig::new(
            "https://example.invalid",
            "token",
        ))
        .expect("client");
        let patch = PullRequestPatch {
            status: Some("completed".to_string()),
            ..PullRequestPatch::default()
        };
        let error = client
            .update_pull_request(
                project,
                repository,
                1,
                &patch,
                PrRequestDeadline::new(DEFAULT_OPERATION_BUDGET),
            )
            .await
            .expect_err("completion is not part of this port");
        assert_eq!(error.kind(), PrClientErrorKind::InvalidArgument);
        assert_eq!(error.write_outcome(), Some(PrWriteOutcome::NotApplied));
    }
}
