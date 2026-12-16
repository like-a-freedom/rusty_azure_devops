//! Discussion use cases: `list_pull_request_threads`,
//! `get_pull_request_thread` and `create_pull_request_thread`.
//!
//! Reads preserve unknown upstream statuses and tombstones. Writes are only
//! allowed on an active pull request, and a started thread is dispatched once.

use azure_devops_client::pull_request as port;
use azure_devops_client::pull_request::{PrClientErrorKind, PrMutation};

use super::comments::{load_thread, require_active_pull_request};
use super::queries::detail;
use super::{PullRequestOperations, paginate, resolve_project, resolve_repository};

use crate::domain::pull_request::{
    CreatePullRequestThreadParams, CursorBinding, GetPullRequestThreadParams,
    ListPullRequestThreadsParams, Page, PrError, PrReason, PrWriteOutcome, PullRequestIdentity,
    ReviewComment, Thread, ThreadContext, ThreadPosition, ThreadStatus,
    UpdatePullRequestThreadParams, Write, decode_cursor, page_limit, validated_comment_content,
    validated_pull_request_id, validated_selector, validated_thread_id,
};

impl PullRequestOperations {
    /// List review threads of a pull request.
    ///
    /// Deleted thread content is hidden. Fully deleted threads are omitted
    /// unless `include_deleted` is true. The optional status filter and the
    /// page cursor apply to the locally filtered list.
    pub async fn list_pull_request_threads(
        &self,
        params: ListPullRequestThreadsParams,
    ) -> Result<Page<Thread>, PrError> {
        self.with_operation("list_pull_request_threads", |deadline| async move {
            let limit = page_limit(params.limit)?;
            let project_selector = validated_selector(&params.project, "project")?;
            let repository_selector = validated_selector(&params.repository, "repository")?;
            let pull_request_id = validated_pull_request_id(params.pull_request_id)?;
            let include_deleted = params.include_deleted.unwrap_or(false);

            let client = self.client()?;
            let project = resolve_project(client, &project_selector, deadline.clone()).await?;
            let resolved =
                resolve_repository(client, &project, &repository_selector, deadline.clone())
                    .await?;
            let project_id = resolved.project.id.clone();
            let repository_id = resolved.repository.id.clone();

            let scope = format!(
                "project:{project_id}:repository:{repository_id}:pull_request:{pull_request_id}"
            );
            let filter = format!(
                "status={};include_deleted={include_deleted}",
                params.status.map(ThreadStatus::as_str).unwrap_or("")
            );
            let binding = CursorBinding {
                operation: "list_pull_request_threads",
                api_version: client.api_version().as_str(),
                scope: &scope,
                filter: Some(&filter),
            };
            // A cursor from another scope or filter is refused before the
            // thread list of that scope is read.
            let offset = params
                .cursor
                .as_deref()
                .map(|cursor| decode_cursor(cursor, &binding))
                .transpose()?
                .unwrap_or(0);

            let raw = client
                .list_pull_request_threads(&project_id, &repository_id, pull_request_id, deadline)
                .await
                .map_err(PrError::from)?;
            let mut threads: Vec<Thread> = raw
                .into_iter()
                .map(thread_from_port)
                .collect::<Result<Vec<_>, _>>()?;
            if !include_deleted {
                threads.retain(|thread| thread.is_deleted != Some(true));
            }
            if let Some(status) = params.status {
                let token = status.as_str();
                threads.retain(|thread| thread.status.as_deref() == Some(token));
            }
            paginate(threads, offset, limit, &binding)
        })
        .await
    }

    /// Read one review thread.
    pub async fn get_pull_request_thread(
        &self,
        params: GetPullRequestThreadParams,
    ) -> Result<Thread, PrError> {
        self.with_operation("get_pull_request_thread", |deadline| async move {
            let project_selector = validated_selector(&params.project, "project")?;
            let repository_selector = validated_selector(&params.repository, "repository")?;
            let pull_request_id = validated_pull_request_id(params.pull_request_id)?;
            let thread_id = validated_thread_id(params.thread_id)?;

            let client = self.client()?;
            let project = resolve_project(client, &project_selector, deadline.clone()).await?;
            let resolved =
                resolve_repository(client, &project, &repository_selector, deadline.clone())
                    .await?;
            let project_id = resolved.project.id.clone();
            let repository_id = resolved.repository.id.clone();

            let raw = client
                .get_pull_request_thread(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    i64::from(thread_id),
                    deadline,
                )
                .await
                .map_err(PrError::from)?;
            let thread = thread_from_port(raw)?;
            if thread.id != thread_id {
                return Err(PrError::new(
                    PrReason::UpstreamRejected,
                    "Azure DevOps described a different thread than the one requested",
                ));
            }
            Ok(thread)
        })
        .await
    }

    /// Start a general review thread with one text comment.
    ///
    /// Discussion writes are allowed only while the pull request is active.
    /// The thread is dispatched once; a lost response names the recovery read.
    pub async fn create_pull_request_thread(
        &self,
        params: CreatePullRequestThreadParams,
    ) -> Result<Write<Thread>, PrError> {
        self.with_operation("create_pull_request_thread", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            let content = validated_comment_content(&params.content).map_err(not_applied)?;

            let client = self.client().map_err(not_applied)?;
            let project = resolve_project(client, &project_selector, deadline.clone())
                .await
                .map_err(not_applied)?;
            let resolved =
                resolve_repository(client, &project, &repository_selector, deadline.clone())
                    .await
                    .map_err(not_applied)?;
            let project_id = resolved.project.id.clone();
            let repository_id = resolved.repository.id.clone();

            let pull_request = client
                .get_pull_request(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    deadline.clone(),
                )
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            let pull_request =
                detail(pull_request, &project_id, &repository_id).map_err(not_applied)?;
            if pull_request.status.as_deref() != Some("active") {
                return Err(not_applied(PrError::new(
                    PrReason::InvalidTransition,
                    "discussion writes require an active pull request",
                )));
            }

            let written = client
                .create_pull_request_thread(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    &content,
                    deadline,
                )
                .await;
            match written {
                Ok(PrMutation::Applied(thread)) => thread_from_port(thread)
                    .map(Write::applied)
                    .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied)),
                Ok(PrMutation::AppliedWithoutResult) => Err(PrError::new(
                    PrReason::WriteResultUnavailable,
                    "Azure DevOps accepted the thread but did not describe it",
                )
                .with_hint(
                    "Read the pull request threads and look for the new root comment before posting again.",
                )
                .with_write_outcome(PrWriteOutcome::Applied)),
                Err(error) if error.kind() == PrClientErrorKind::Conflict => Err(PrError::new(
                    PrReason::RevisionConflict,
                    "Azure DevOps reports that the pull request changed since it was read",
                )
                .with_write_outcome(PrWriteOutcome::NotApplied)),
                Err(error) => {
                    let unknown = error.write_outcome()
                        == Some(azure_devops_client::pull_request::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    Err(if unknown {
                        mapped.with_hint(
                            "Do not repeat the thread. Read the pull request threads and look for your root comment before posting again.",
                        )
                    } else {
                        mapped
                    })
                }
            }
        })
        .await
    }

    /// Resolve or reopen a review thread by changing its status.
    ///
    /// The PATCH carries only `status`. A deleted thread or an inactive pull
    /// request is refused before the write; the write is dispatched once.
    pub async fn update_pull_request_thread(
        &self,
        params: UpdatePullRequestThreadParams,
    ) -> Result<Write<Thread>, PrError> {
        self.with_operation("update_pull_request_thread", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            let thread_id = validated_thread_id(params.thread_id).map_err(not_applied)?;
            let status = params.status;

            let client = self.client().map_err(not_applied)?;
            let project = resolve_project(client, &project_selector, deadline.clone())
                .await
                .map_err(not_applied)?;
            let resolved =
                resolve_repository(client, &project, &repository_selector, deadline.clone())
                    .await
                    .map_err(not_applied)?;
            let project_id = resolved.project.id.clone();
            let repository_id = resolved.repository.id.clone();

            require_active_pull_request(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;
            load_thread(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                thread_id,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;

            let target = port::ThreadTarget {
                project_id: &project_id,
                repository_id: &repository_id,
                pull_request_id,
                thread_id: i64::from(thread_id),
            };
            let written = client
                .update_pull_request_thread(&target, status.as_str(), deadline)
                .await;
            match written {
                Ok(PrMutation::Applied(thread)) => {
                    let updated = thread_from_port(thread)
                        .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied))?;
                    if updated.id != thread_id {
                        return Err(PrError::new(
                            PrReason::UpstreamRejected,
                            "Azure DevOps described a different thread than the one updated",
                        )
                        .with_write_outcome(PrWriteOutcome::Applied));
                    }
                    match updated.status.as_deref() {
                        Some(reported) if reported == status.as_str() => Ok(Write::applied(updated)),
                        Some(_) => Err(PrError::new(
                            PrReason::UpstreamRejected,
                            format!("the thread did not become {}", status.as_str()),
                        )
                        .with_write_outcome(PrWriteOutcome::Applied)),
                        None => Err(PrError::new(
                            PrReason::WriteResultUnavailable,
                            "Azure DevOps accepted the status change but did not report the new status",
                        )
                        .with_hint("Read the thread to confirm its status.")
                        .with_write_outcome(PrWriteOutcome::Applied)),
                    }
                }
                Ok(PrMutation::AppliedWithoutResult) => Err(PrError::new(
                    PrReason::WriteResultUnavailable,
                    "Azure DevOps accepted the status change but did not describe the thread",
                )
                .with_hint("Read the thread to confirm its status.")
                .with_write_outcome(PrWriteOutcome::Applied)),
                Err(error) if error.kind() == PrClientErrorKind::Conflict => Err(PrError::new(
                    PrReason::RevisionConflict,
                    "Azure DevOps reports that the thread changed since it was read",
                )
                .with_write_outcome(PrWriteOutcome::NotApplied)),
                Err(error) => {
                    let unknown = error.write_outcome()
                        == Some(azure_devops_client::pull_request::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    Err(if unknown {
                        mapped.with_hint(
                            "Do not repeat the status change. Read the thread and check its status before acting again.",
                        )
                    } else {
                        mapped
                    })
                }
            }
        })
        .await
    }
}

pub(super) fn thread_from_port(thread: port::PullRequestThread) -> Result<Thread, PrError> {
    Ok(Thread {
        id: positive_u32(thread.id, "thread_id")?,
        status: thread.status,
        comments: thread
            .comments
            .into_iter()
            .map(comment_from_port)
            .collect::<Result<Vec<_>, _>>()?,
        thread_context: thread.thread_context.map(context_from_port),
        published_date: thread.published_date,
        last_updated_date: thread.last_updated_date,
        is_deleted: thread.is_deleted,
    })
}

pub(super) fn comment_from_port(
    comment: port::PullRequestComment,
) -> Result<ReviewComment, PrError> {
    Ok(ReviewComment {
        id: positive_u32(comment.id, "comment_id")?,
        parent_comment_id: non_negative_u32(comment.parent_comment_id, "parent_comment_id")?,
        author: mapped_identity(comment.author)?,
        content: comment.content,
        comment_type: comment.comment_type,
        published_date: comment.published_date,
        last_updated_date: comment.last_updated_date,
        last_content_updated_date: comment.last_content_updated_date,
        is_deleted: comment.is_deleted,
        deleted_date: comment.deleted_date,
    })
}

fn mapped_identity(
    identity: Option<port::PullRequestIdentity>,
) -> Result<Option<PullRequestIdentity>, PrError> {
    identity
        .map(|identity| {
            Ok(PullRequestIdentity {
                id: crate::domain::pull_request::observed_guid(&identity.id, "author id")?,
                display_name: identity.display_name,
                unique_name: identity.unique_name,
            })
        })
        .transpose()
}

fn context_from_port(context: port::PullRequestThreadContext) -> ThreadContext {
    ThreadContext {
        file_path: context.file_path,
        left_file_start: context.left_file_start.map(position_from_port),
        left_file_end: context.left_file_end.map(position_from_port),
        right_file_start: context.right_file_start.map(position_from_port),
        right_file_end: context.right_file_end.map(position_from_port),
    }
}

fn position_from_port(position: port::PullRequestThreadPosition) -> ThreadPosition {
    ThreadPosition {
        line: position.line,
        offset: position.offset,
    }
}

fn positive_u32(value: i64, field: &str) -> Result<u32, PrError> {
    u32::try_from(value)
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            PrError::new(
                PrReason::UpstreamRejected,
                format!("{field} is outside the supported range"),
            )
        })
}

fn non_negative_u32(value: i64, field: &str) -> Result<u32, PrError> {
    u32::try_from(value).map_err(|_| {
        PrError::new(
            PrReason::UpstreamRejected,
            format!("{field} is outside the supported range"),
        )
    })
}
