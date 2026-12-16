//! Reviewer assignment use cases: `list_pull_request_reviewers`,
//! `add_pull_request_reviewer` and `remove_pull_request_reviewer`.

use azure_devops_client::pull_request as port;

use super::comments::authenticated_guid;
use super::queries::detail;
use super::{PullRequestOperations, paginate, resolve_project, resolve_repository};
use crate::domain::pull_request::{
    AddPullRequestReviewerParams, CommitId, CursorBinding, ListPullRequestReviewersParams, Page,
    PrError, PrReason, PrWriteOutcome, PullRequestIdentity, RemovePullRequestReviewerParams,
    Reviewer, ReviewerAck, VotePullRequestParams, VoteReceipt, Write, canonical_guid,
    decode_cursor, observed_commit_id, observed_guid, page_limit, validated_pull_request_id,
    validated_selector,
};

impl PullRequestOperations {
    /// List reviewers assigned to a pull request, including group attribution.
    pub async fn list_pull_request_reviewers(
        &self,
        params: ListPullRequestReviewersParams,
    ) -> Result<Page<Reviewer>, PrError> {
        self.with_operation("list_pull_request_reviewers", |deadline| async move {
            let limit = page_limit(params.limit)?;
            let project_selector = validated_selector(&params.project, "project")?;
            let repository_selector = validated_selector(&params.repository, "repository")?;
            let pull_request_id = validated_pull_request_id(params.pull_request_id)?;

            let client = self.client()?;
            let (project_id, repository_id) = resolve_scope(
                client,
                &project_selector,
                &repository_selector,
                deadline.clone(),
            )
            .await?;
            let scope = scope_token(&project_id, &repository_id, pull_request_id);
            let binding = CursorBinding {
                operation: "list_pull_request_reviewers",
                api_version: client.api_version().as_str(),
                scope: &scope,
                filter: None,
            };
            let offset = params
                .cursor
                .as_deref()
                .map(|cursor| decode_cursor(cursor, &binding))
                .transpose()?
                .unwrap_or_default();

            let raw = client
                .list_pull_request_reviewers(&project_id, &repository_id, pull_request_id, deadline)
                .await
                .map_err(PrError::from)?;
            let reviewers = raw
                .into_iter()
                .map(reviewer_from_port)
                .collect::<Result<Vec<_>, _>>()?;
            paginate(reviewers, offset, limit, &binding)
        })
        .await
    }

    /// Assign a reviewer GUID with initial vote 0 without overwriting an
    /// existing reviewer's vote.
    pub async fn add_pull_request_reviewer(
        &self,
        params: AddPullRequestReviewerParams,
    ) -> Result<Write<Reviewer>, PrError> {
        self.with_operation("add_pull_request_reviewer", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            let reviewer_id =
                canonical_guid(&params.reviewer_id, "reviewer_id").map_err(not_applied)?;
            let desired_required = params.required.unwrap_or(false);

            let client = self.client().map_err(not_applied)?;
            let (project_id, repository_id) = resolve_scope(
                client,
                &project_selector,
                &repository_selector,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;

            ensure_active_pr(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;

            let current = client
                .list_pull_request_reviewers(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    deadline.clone(),
                )
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;

            if let Some(existing) = current
                .into_iter()
                .find(|entry| entry.identity.id.eq_ignore_ascii_case(&reviewer_id))
            {
                let existing = reviewer_from_port(existing).map_err(not_applied)?;
                return match existing.is_required {
                    None => Err(not_applied(PrError::new(
                        PrReason::UpstreamRejected,
                        "existing reviewer assignment does not report whether it is required",
                    ))),
                    Some(existing_required) if existing_required != desired_required => {
                        Err(not_applied(PrError::new(
                            PrReason::InvalidTransition,
                            format!(
                                "reviewer {reviewer_id} is already assigned as {} (requested {})",
                                if existing_required {
                                    "required"
                                } else {
                                    "optional"
                                },
                                if desired_required {
                                    "required"
                                } else {
                                    "optional"
                                }
                            ),
                        )))
                    }
                    Some(_) => Ok(Write::unchanged(existing)),
                };
            }

            let written = client
                .upsert_pull_request_reviewer(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    &reviewer_id,
                    0,
                    Some(desired_required),
                    deadline,
                )
                .await;
            match written {
                Ok(port::PrMutation::Applied(record)) => {
                    let reviewer = reviewer_from_port(record)
                        .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied))?;
                    if !reviewer.identity.id.eq_ignore_ascii_case(&reviewer_id) {
                        return Err(PrError::new(
                            PrReason::UpstreamRejected,
                            "Azure DevOps returned a different reviewer than the one requested",
                        )
                        .with_write_outcome(PrWriteOutcome::Applied));
                    }
                    Ok(Write::applied(reviewer))
                }
                Ok(port::PrMutation::AppliedWithoutResult) => Err(PrError::new(
                    PrReason::WriteResultUnavailable,
                    "Azure DevOps added the reviewer but did not return the reviewer record",
                )
                .with_hint("Run list_pull_request_reviewers to confirm the assignment.")
                .with_write_outcome(PrWriteOutcome::Applied)),
                Err(error) if error.kind() == port::PrClientErrorKind::Conflict => {
                    Err(not_applied(PrError::new(
                        PrReason::RevisionConflict,
                        "Azure DevOps reports that the pull request changed since it was read",
                    )))
                }
                Err(error) => {
                    let unknown = error.write_outcome() == Some(port::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    Err(if unknown {
                        mapped.with_hint(format!(
                            "Do not repeat blindly. Run list_pull_request_reviewers on pull request #{pull_request_id} to check whether {reviewer_id} was added."
                        ))
                    } else {
                        mapped
                    })
                }
            }
        })
        .await
    }

    /// Remove an optional reviewer assignment after explicit confirmation.
    pub async fn remove_pull_request_reviewer(
        &self,
        params: RemovePullRequestReviewerParams,
    ) -> Result<Write<ReviewerAck>, PrError> {
        self.with_operation("remove_pull_request_reviewer", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            let reviewer_id =
                canonical_guid(&params.reviewer_id, "reviewer_id").map_err(not_applied)?;
            if params.confirm != Some(true) {
                return Err(not_applied(PrError::new(
                    PrReason::ConfirmationRequired,
                    "removing a reviewer requires confirm=true",
                )));
            }

            let client = self.client().map_err(not_applied)?;
            let (project_id, repository_id) = resolve_scope(
                client,
                &project_selector,
                &repository_selector,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;

            ensure_active_pr(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;

            let current = client
                .list_pull_request_reviewers(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    deadline.clone(),
                )
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;

            let existing = current
                .into_iter()
                .find(|entry| entry.identity.id.eq_ignore_ascii_case(&reviewer_id))
                .ok_or_else(|| {
                    not_applied(PrError::new(
                        PrReason::NotFound,
                        format!(
                            "reviewer {reviewer_id} is not assigned to pull request #{pull_request_id}"
                        ),
                    ))
                })?;

            match existing.is_required {
                Some(true) => {
                    return Err(not_applied(PrError::new(
                        PrReason::PolicyBlocked,
                        format!(
                            "reviewer {reviewer_id} is required and cannot be removed"
                        ),
                    )));
                }
                None => {
                    return Err(not_applied(PrError::new(
                        PrReason::UpstreamRejected,
                        format!(
                            "reviewer {reviewer_id} does not report whether it is required; refusing removal without policy verification"
                        ),
                    )));
                }
                Some(false) => {}
            }

            match client
                .delete_pull_request_reviewer(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    &reviewer_id,
                    deadline,
                )
                .await
            {
                Ok(_) => Ok(Write::applied(ReviewerAck {
                    pull_request_id: pull_request_id as u32,
                    reviewer_id,
                    removed: true,
                })),
                Err(error) if error.kind() == port::PrClientErrorKind::Conflict => {
                    Err(not_applied(PrError::new(
                        PrReason::RevisionConflict,
                        "Azure DevOps reports that the pull request changed since it was read",
                    )))
                }
                Err(error) => {
                    let unknown = error.write_outcome() == Some(port::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    Err(if unknown {
                        mapped.with_hint(format!(
                            "Do not repeat blindly. Run list_pull_request_reviewers on pull request #{pull_request_id} to check whether {reviewer_id} is still assigned."
                        ))
                    } else {
                        mapped
                    })
                }
            }
        })
        .await
    }

    /// Cast or clear the authenticated caller's reviewer vote after verifying
    /// that the live PR and source branch match `expected_source_commit`.
    pub async fn vote_pull_request(
        &self,
        params: VotePullRequestParams,
    ) -> Result<Write<VoteReceipt>, PrError> {
        self.with_operation("vote_pull_request", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            let expected_commit =
                CommitId::parse(&params.expected_source_commit, "expected_source_commit")
                    .map_err(not_applied)?;

            let client = self.client().map_err(not_applied)?;
            let (project_id, repository_id) = resolve_scope(
                client,
                &project_selector,
                &repository_selector,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;

            let caller_id = authenticated_guid(client, deadline.clone())
                .await
                .map_err(not_applied)?;

            let pr_raw = client
                .get_pull_request(&project_id, &repository_id, pull_request_id, deadline.clone())
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            let pr = detail(pr_raw, &project_id, &repository_id).map_err(not_applied)?;
            if pr.status.as_deref() != Some("active") {
                return Err(not_applied(PrError::new(
                    PrReason::InvalidTransition,
                    "votes can only be cast on an active pull request",
                )));
            }
            if pr.reviewers.iter().any(|reviewer| {
                reviewer.identity.id.eq_ignore_ascii_case(&caller_id)
                    && reviewer.is_container == Some(true)
            }) {
                return Err(not_applied(PrError::new(
                    PrReason::AccessDenied,
                    "cannot vote on behalf of a group or container identity",
                )));
            }

            let _ = self
                .verify_head_with_deadline(&project_id, &pr, &expected_commit, deadline.clone())
                .await
                .map_err(not_applied)?;

            let vote_num = params.vote.as_i64();
            let written = client
                .upsert_pull_request_reviewer(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    &caller_id,
                    vote_num,
                    None,
                    deadline.clone(),
                )
                .await;
            match written {
                Ok(port::PrMutation::Applied(entry)) => {
                    let entry = reviewer_from_port(entry)
                        .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied))?;
                    if entry.is_container == Some(true)
                        || !entry.identity.id.eq_ignore_ascii_case(&caller_id)
                    {
                        return Err(PrError::new(
                            PrReason::AccessDenied,
                            "Azure DevOps returned a group or non-caller reviewer for the vote",
                        )
                        .with_write_outcome(PrWriteOutcome::Applied));
                    }
                }
                Ok(port::PrMutation::AppliedWithoutResult) => {}
                Err(error) if error.kind() == port::PrClientErrorKind::Conflict => {
                    return Err(not_applied(PrError::new(
                        PrReason::RevisionConflict,
                        "Azure DevOps reports that the pull request changed while voting",
                    )));
                }
                Err(error) => {
                    let unknown = error.write_outcome() == Some(port::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    return Err(if unknown {
                        mapped.with_hint(format!(
                            "Do not repeat blindly. Run list_pull_request_reviewers on pull request #{pull_request_id} to check your recorded vote."
                        ))
                    } else {
                        mapped
                    });
                }
            }

            let reviewers_after = client
                .list_pull_request_reviewers(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    deadline.clone(),
                )
                .await
                .map_err(|error| {
                    PrError::from(error)
                        .with_hint(format!(
                            "Vote was submitted, but re-reading reviewers on pull request #{pull_request_id} failed."
                        ))
                        .with_write_outcome(PrWriteOutcome::Applied)
                })?;
            let recorded = reviewers_after
                .into_iter()
                .find(|entry| entry.identity.id.eq_ignore_ascii_case(&caller_id))
                .map(reviewer_from_port)
                .transpose()
                .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied))?
                .ok_or_else(|| {
                    PrError::new(
                        PrReason::WriteResultUnavailable,
                        "vote was submitted, but the caller reviewer entry was not returned on re-read",
                    )
                    .with_hint(format!(
                        "Run list_pull_request_reviewers on pull request #{pull_request_id} to inspect your vote."
                    ))
                    .with_write_outcome(PrWriteOutcome::Applied)
                })?;
            if recorded.is_container == Some(true) {
                return Err(PrError::new(
                    PrReason::AccessDenied,
                    "cannot vote on behalf of a group or container identity",
                )
                .with_write_outcome(PrWriteOutcome::Applied));
            }
            if recorded.vote != vote_num {
                return Err(PrError::new(
                    PrReason::UpstreamRejected,
                    format!(
                        "Azure DevOps recorded vote {} instead of requested {vote_num}",
                        recorded.vote
                    ),
                )
                .with_write_outcome(PrWriteOutcome::Applied));
            }

            let observed_source_commit = observe_post_vote_head(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                pr.source_ref_name.as_deref(),
                &expected_commit,
                deadline,
            )
            .await;
            let head_changed_after_vote =
                !observed_source_commit.eq_ignore_ascii_case(expected_commit.as_str());

            Ok(Write::applied(VoteReceipt {
                pull_request_id: pull_request_id as u32,
                reviewer: recorded,
                expected_source_commit: expected_commit.as_str().to_string(),
                observed_source_commit,
                head_changed_after_vote,
            }))
        })
        .await
    }
}

async fn observe_post_vote_head(
    client: &std::sync::Arc<dyn port::PullRequestClient>,
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
    fallback_source_ref: Option<&str>,
    expected: &CommitId,
    deadline: port::PrRequestDeadline,
) -> String {
    let pr_after = client
        .get_pull_request(project_id, repository_id, pull_request_id, deadline.clone())
        .await
        .ok()
        .and_then(|raw| detail(raw, project_id, repository_id).ok());
    let source_ref = pr_after
        .as_ref()
        .and_then(|p| p.source_ref_name.as_deref())
        .or(fallback_source_ref);

    if let Some(source_ref) = source_ref {
        let short = source_ref.trim_start_matches("refs/heads/");
        if let Ok(refs) = client
            .list_refs(project_id, repository_id, Some(short), deadline)
            .await
            && let Some(branch) = refs.into_iter().find(|b| b.ref_name == source_ref)
            && let Ok(branch_sha) = observed_commit_id(&branch.object_id, "branch objectId")
            && !branch_sha.eq_ignore_ascii_case(expected.as_str())
        {
            return branch_sha;
        }
    }

    if let Some(pr_sha) = pr_after.and_then(|p| p.source_commit_id)
        && !pr_sha.eq_ignore_ascii_case(expected.as_str())
    {
        return pr_sha;
    }

    expected.as_str().to_string()
}

async fn resolve_scope(
    client: &std::sync::Arc<dyn port::PullRequestClient>,
    project_selector: &str,
    repository_selector: &str,
    deadline: port::PrRequestDeadline,
) -> Result<(String, String), PrError> {
    let project = resolve_project(client, project_selector, deadline.clone()).await?;
    let resolved = resolve_repository(client, &project, repository_selector, deadline).await?;
    Ok((resolved.project.id, resolved.repository.id))
}

async fn ensure_active_pr(
    client: &std::sync::Arc<dyn port::PullRequestClient>,
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
    deadline: port::PrRequestDeadline,
) -> Result<(), PrError> {
    let pull_request = client
        .get_pull_request(project_id, repository_id, pull_request_id, deadline)
        .await
        .map_err(PrError::from)?;
    if pull_request.status.as_deref() != Some("active") {
        return Err(PrError::new(
            PrReason::InvalidTransition,
            "reviewer assignments can only be changed on an active pull request",
        ));
    }
    Ok(())
}

fn scope_token(project_id: &str, repository_id: &str, pull_request_id: i64) -> String {
    format!("project:{project_id}:repository:{repository_id}:pull_request:{pull_request_id}")
}

pub(super) fn reviewer_from_port(reviewer: port::PullRequestReviewer) -> Result<Reviewer, PrError> {
    let identity = convert_identity(reviewer.identity)?;
    let voted_for = reviewer
        .voted_for
        .into_iter()
        .map(convert_identity)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Reviewer {
        identity,
        vote: reviewer.vote,
        is_required: reviewer.is_required,
        is_container: reviewer.is_container,
        has_declined: reviewer.has_declined,
        voted_for,
    })
}

fn convert_identity(identity: port::PullRequestIdentity) -> Result<PullRequestIdentity, PrError> {
    Ok(PullRequestIdentity {
        id: observed_guid(&identity.id, "identity id")?,
        display_name: identity.display_name,
        unique_name: identity.unique_name,
    })
}
