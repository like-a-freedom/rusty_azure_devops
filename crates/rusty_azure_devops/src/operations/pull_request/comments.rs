//! Comment moderation use cases: `reply_pull_request_comment`,
//! `update_pull_request_comment` and `delete_pull_request_comment`.
//!
//! Every write checks that the pull request is active, that the target
//! belongs to the addressed thread and that the authenticated user owns the
//! comment before anything is sent. The writes are dispatched once.

use std::sync::Arc;

use azure_devops_client::pull_request::{
    CommentTarget, PrClientErrorKind, PrMutation, PrRequestDeadline, PullRequestClient,
};

use super::queries::detail;
use super::threads::{comment_from_port, thread_from_port};
use super::{PullRequestOperations, resolve_project, resolve_repository};

use crate::domain::pull_request::{
    CommentAck, DeletePullRequestCommentParams, PrError, PrReason, PrWriteOutcome,
    ReplyPullRequestCommentParams, ReviewComment, Thread, UpdatePullRequestCommentParams, Write,
    is_non_nil_guid, validated_comment_content, validated_comment_id, validated_pull_request_id,
    validated_selector, validated_thread_id,
};

impl PullRequestOperations {
    /// Reply to a comment in a review thread.
    ///
    /// The parent must belong to the addressed thread and be a live text
    /// comment. The reply is dispatched once.
    pub async fn reply_pull_request_comment(
        &self,
        params: ReplyPullRequestCommentParams,
    ) -> Result<Write<ReviewComment>, PrError> {
        self.with_operation("reply_pull_request_comment", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            let thread_id = validated_thread_id(params.thread_id).map_err(not_applied)?;
            let parent_comment_id =
                validated_comment_id(params.parent_comment_id).map_err(not_applied)?;
            let content = validated_comment_content(&params.content).map_err(not_applied)?;

            let client = self.client().map_err(not_applied)?;
            let (project_id, repository_id) =
                resolve_scope(client, &project_selector, &repository_selector, deadline.clone())
                    .await
                    .map_err(not_applied)?;
            require_active_pull_request(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;
            let thread = load_thread(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                thread_id,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;
            let parent =
                find_comment(&thread, parent_comment_id).map_err(not_applied)?;
            require_live_text(parent).map_err(not_applied)?;

            let target = CommentTarget {
                project_id: &project_id,
                repository_id: &repository_id,
                pull_request_id,
                thread_id: i64::from(thread_id),
            };
            let written = client
                .reply_pull_request_comment(
                    &target,
                    i64::from(parent_comment_id),
                    &content,
                    deadline,
                )
                .await;
            match written {
                Ok(PrMutation::Applied(comment)) => {
                    let reply = comment_from_port(comment)
                        .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied))?;
                    if reply.parent_comment_id != parent_comment_id {
                        return Err(PrError::new(
                            PrReason::UpstreamRejected,
                            "Azure DevOps described a reply to a different comment",
                        )
                        .with_write_outcome(PrWriteOutcome::Applied));
                    }
                    Ok(Write::applied(reply))
                }
                Ok(PrMutation::AppliedWithoutResult) => Err(PrError::new(
                    PrReason::WriteResultUnavailable,
                    "Azure DevOps accepted the reply but did not describe it",
                )
                .with_hint("Read the thread and look for your reply before posting again.")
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
                            "Do not repeat the reply. Read the thread and look for your comment before posting again.",
                        )
                    } else {
                        mapped
                    })
                }
            }
        })
        .await
    }

    /// Edit the content of an owned live text comment.
    pub async fn update_pull_request_comment(
        &self,
        params: UpdatePullRequestCommentParams,
    ) -> Result<Write<ReviewComment>, PrError> {
        self.with_operation("update_pull_request_comment", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            let thread_id = validated_thread_id(params.thread_id).map_err(not_applied)?;
            let comment_id = validated_comment_id(params.comment_id).map_err(not_applied)?;
            let content = validated_comment_content(&params.content).map_err(not_applied)?;

            let client = self.client().map_err(not_applied)?;
            let (project_id, repository_id) =
                resolve_scope(client, &project_selector, &repository_selector, deadline.clone())
                    .await
                    .map_err(not_applied)?;
            require_active_pull_request(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;
            let thread = load_thread(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                thread_id,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;
            let comment = find_comment(&thread, comment_id).map_err(not_applied)?;
            require_author(
                comment,
                &authenticated_guid(client, deadline.clone())
                    .await
                    .map_err(not_applied)?,
            )
            .map_err(not_applied)?;
            require_live_text(comment).map_err(not_applied)?;

            let target = CommentTarget {
                project_id: &project_id,
                repository_id: &repository_id,
                pull_request_id,
                thread_id: i64::from(thread_id),
            };
            let written = client
                .update_pull_request_comment(
                    &target,
                    i64::from(comment_id),
                    &content,
                    deadline,
                )
                .await;
            match written {
                Ok(PrMutation::Applied(comment)) => {
                    let updated = comment_from_port(comment)
                        .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied))?;
                    if updated.id != comment_id {
                        return Err(PrError::new(
                            PrReason::UpstreamRejected,
                            "Azure DevOps described a different comment than the one edited",
                        )
                        .with_write_outcome(PrWriteOutcome::Applied));
                    }
                    Ok(Write::applied(updated))
                }
                Ok(PrMutation::AppliedWithoutResult) => Err(PrError::new(
                    PrReason::WriteResultUnavailable,
                    "Azure DevOps accepted the edit but did not describe the comment",
                )
                .with_hint("Read the thread to confirm the stored comment.")
                .with_write_outcome(PrWriteOutcome::Applied)),
                Err(error) if error.kind() == PrClientErrorKind::Conflict => Err(PrError::new(
                    PrReason::RevisionConflict,
                    "Azure DevOps reports that the comment changed since it was read",
                )
                .with_write_outcome(PrWriteOutcome::NotApplied)),
                Err(error) => {
                    let unknown = error.write_outcome()
                        == Some(azure_devops_client::pull_request::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    Err(if unknown {
                        mapped.with_hint(
                            "Do not repeat the edit. Read the thread and compare the comment before editing again.",
                        )
                    } else {
                        mapped
                    })
                }
            }
        })
        .await
    }

    /// Delete an owned live text comment after explicit confirmation.
    ///
    /// The comment may remain as a tombstone or disappear with the last
    /// visible content of its thread. The write is dispatched once.
    pub async fn delete_pull_request_comment(
        &self,
        params: DeletePullRequestCommentParams,
    ) -> Result<Write<CommentAck>, PrError> {
        self.with_operation("delete_pull_request_comment", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            let thread_id = validated_thread_id(params.thread_id).map_err(not_applied)?;
            let comment_id = validated_comment_id(params.comment_id).map_err(not_applied)?;
            if params.confirm != Some(true) {
                return Err(not_applied(PrError::new(
                    PrReason::ConfirmationRequired,
                    "deleting a review comment requires confirm=true",
                )));
            }

            let client = self.client().map_err(not_applied)?;
            let (project_id, repository_id) =
                resolve_scope(client, &project_selector, &repository_selector, deadline.clone())
                    .await
                    .map_err(not_applied)?;
            require_active_pull_request(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;
            let thread = load_thread(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                thread_id,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;
            let comment = find_comment(&thread, comment_id).map_err(not_applied)?;
            require_author(
                comment,
                &authenticated_guid(client, deadline.clone())
                    .await
                    .map_err(not_applied)?,
            )
            .map_err(not_applied)?;
            require_live_text(comment).map_err(not_applied)?;

            let target = CommentTarget {
                project_id: &project_id,
                repository_id: &repository_id,
                pull_request_id,
                thread_id: i64::from(thread_id),
            };
            let written = client
                .delete_pull_request_comment(&target, i64::from(comment_id), deadline.clone())
                .await;
            match written {
                Ok(PrMutation::Applied(())) => {
                    let ack = readback_after_delete(
                        client,
                        &project_id,
                        &repository_id,
                        pull_request_id,
                        thread_id,
                        comment_id,
                        deadline,
                    )
                    .await?;
                    Ok(Write::applied(ack))
                }
                Ok(PrMutation::AppliedWithoutResult) => Err(PrError::new(
                    PrReason::WriteResultUnavailable,
                    "Azure DevOps accepted the deletion but did not confirm it",
                )
                .with_hint("Read the thread to confirm the deletion.")
                .with_write_outcome(PrWriteOutcome::Applied)),
                Err(error) if error.kind() == PrClientErrorKind::Conflict => Err(PrError::new(
                    PrReason::RevisionConflict,
                    "Azure DevOps reports that the comment changed since it was read",
                )
                .with_write_outcome(PrWriteOutcome::NotApplied)),
                Err(error) => {
                    let unknown = error.write_outcome()
                        == Some(azure_devops_client::pull_request::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    Err(if unknown {
                        mapped.with_hint(
                            "Do not repeat the delete. Read the thread to confirm the comment state.",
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

async fn resolve_scope(
    client: &Arc<dyn PullRequestClient>,
    project_selector: &str,
    repository_selector: &str,
    deadline: PrRequestDeadline,
) -> Result<(String, String), PrError> {
    let project = resolve_project(client, project_selector, deadline.clone()).await?;
    let resolved = resolve_repository(client, &project, repository_selector, deadline).await?;
    Ok((resolved.project.id, resolved.repository.id))
}

pub(super) async fn require_active_pull_request(
    client: &Arc<dyn PullRequestClient>,
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
    deadline: PrRequestDeadline,
) -> Result<(), PrError> {
    let pull_request = client
        .get_pull_request(project_id, repository_id, pull_request_id, deadline)
        .await
        .map_err(PrError::from)?;
    let pull_request = detail(pull_request, project_id, repository_id)?;
    if pull_request.status.as_deref() != Some("active") {
        return Err(PrError::new(
            PrReason::InvalidTransition,
            "discussion writes require an active pull request",
        ));
    }
    Ok(())
}

pub(super) async fn load_thread(
    client: &Arc<dyn PullRequestClient>,
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
    thread_id: u32,
    deadline: PrRequestDeadline,
) -> Result<Thread, PrError> {
    let raw = client
        .get_pull_request_thread(
            project_id,
            repository_id,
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
    if thread.is_deleted == Some(true) {
        return Err(PrError::new(
            PrReason::InvalidTransition,
            "a deleted thread cannot be modified",
        ));
    }
    Ok(thread)
}

fn find_comment(thread: &Thread, comment_id: u32) -> Result<&ReviewComment, PrError> {
    thread
        .comments
        .iter()
        .find(|comment| comment.id == comment_id)
        .ok_or_else(|| {
            PrError::new(
                PrReason::NotFound,
                format!("comment #{comment_id} is not in thread #{}", thread.id),
            )
        })
}

fn require_live_text(comment: &ReviewComment) -> Result<(), PrError> {
    if comment.is_deleted == Some(true) {
        return Err(PrError::new(
            PrReason::InvalidTransition,
            "a deleted comment cannot be modified",
        ));
    }
    if comment.comment_type.as_deref() != Some("text") {
        return Err(PrError::new(
            PrReason::InvalidTransition,
            "only text comments can be modified; system events are read-only",
        ));
    }
    Ok(())
}

pub(super) async fn authenticated_guid(
    client: &Arc<dyn PullRequestClient>,
    deadline: PrRequestDeadline,
) -> Result<String, PrError> {
    let identity = client
        .authenticated_user(deadline)
        .await
        .map_err(PrError::from)?;
    if !is_non_nil_guid(identity.as_str()) {
        return Err(PrError::new(
            PrReason::IdentityUnavailable,
            "connectionData returned an unusable authenticated user id",
        ));
    }
    Ok(identity.as_str().to_ascii_lowercase())
}

fn require_author(comment: &ReviewComment, identity: &str) -> Result<(), PrError> {
    let author = comment
        .author
        .as_ref()
        .map(|author| author.id.as_str())
        .unwrap_or("");
    if !author.eq_ignore_ascii_case(identity) {
        return Err(PrError::new(
            PrReason::AccessDenied,
            "only the authenticated author can modify this comment",
        ));
    }
    Ok(())
}

async fn readback_after_delete(
    client: &Arc<dyn PullRequestClient>,
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
    thread_id: u32,
    comment_id: u32,
    deadline: PrRequestDeadline,
) -> Result<CommentAck, PrError> {
    let raw = client
        .get_pull_request_thread(
            project_id,
            repository_id,
            pull_request_id,
            i64::from(thread_id),
            deadline,
        )
        .await;
    match raw {
        Ok(raw) => {
            let thread = thread_from_port(raw)
                .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied))?;
            let tombstone_retained = if thread.is_deleted == Some(true) {
                Some(true)
            } else {
                match thread
                    .comments
                    .iter()
                    .find(|comment| comment.id == comment_id)
                {
                    None => Some(false),
                    Some(comment) if comment.is_deleted == Some(true) => Some(true),
                    Some(_) => {
                        return Err(PrError::new(
                            PrReason::UpstreamRejected,
                            "the comment is still live after a confirmed deletion",
                        )
                        .with_write_outcome(PrWriteOutcome::Applied));
                    }
                }
            };
            Ok(CommentAck {
                thread_id,
                comment_id,
                deleted: true,
                tombstone_retained,
            })
        }
        Err(error) if error.kind() == PrClientErrorKind::NotFound => {
            // Deleting the last visible comment can remove the thread.
            Ok(CommentAck {
                thread_id,
                comment_id,
                deleted: true,
                tombstone_retained: Some(false),
            })
        }
        Err(_) => Err(PrError::new(
            PrReason::WriteResultUnavailable,
            "the comment was deleted but the thread could not be read back",
        )
        .with_hint("Read the thread to confirm the deletion.")
        .with_write_outcome(PrWriteOutcome::Applied)),
    }
}
