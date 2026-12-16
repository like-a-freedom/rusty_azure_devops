//! Lifecycle use cases: `abandon_pull_request` and `reactivate_pull_request`.
//!
//! Both move a pull request between `active` and `abandoned` with one status
//! PATCH. The pull request is never deleted; its ID and history are kept.

use std::sync::Arc;

use azure_devops_client::pull_request::{
    PrClientErrorKind, PrMutation, PrRequestDeadline, PullRequestClient, PullRequestPatch,
};

use super::queries::detail;
use super::{PullRequestOperations, resolve_project, resolve_repository};

use crate::domain::pull_request::{
    AbandonPullRequestParams, CommitId, PrError, PrReason, PrWriteOutcome, PullRequest,
    ReactivatePullRequestParams, Write, observed_commit_id, validated_pull_request_id,
    validated_selector,
};

impl PullRequestOperations {
    /// Abandon an active pull request. It is kept, never deleted.
    ///
    /// An explicit `confirm=true` is required; without it the call is refused
    /// with `confirmation_required` and nothing is written.
    pub async fn abandon_pull_request(
        &self,
        params: AbandonPullRequestParams,
    ) -> Result<Write<PullRequest>, PrError> {
        self.with_operation("abandon_pull_request", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            if params.confirm != Some(true) {
                return Err(not_applied(PrError::new(
                    PrReason::ConfirmationRequired,
                    "abandoning a pull request requires confirm=true",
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
            transition(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                "active",
                "abandoned",
                deadline,
            )
            .await
        })
        .await
    }

    /// Reactivate an abandoned pull request.
    pub async fn reactivate_pull_request(
        &self,
        params: ReactivatePullRequestParams,
    ) -> Result<Write<PullRequest>, PrError> {
        self.with_operation("reactivate_pull_request", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;

            let client = self.client().map_err(not_applied)?;
            let (project_id, repository_id) = resolve_scope(
                client,
                &project_selector,
                &repository_selector,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;
            transition(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                "abandoned",
                "active",
                deadline,
            )
            .await
        })
        .await
    }

    /// Verify that both the pull request's last merge source commit and the
    /// live source branch head match `expected`.
    #[allow(dead_code)]
    pub(crate) async fn verify_head(
        &self,
        pr: &PullRequest,
        expected: &CommitId,
    ) -> Result<(), PrError> {
        let client = self.client()?;
        let project_id = pr.project_id.as_deref().ok_or_else(|| {
            PrError::new(
                PrReason::ScopeUnverified,
                "pull request did not report project_id for head verification",
            )
        })?;
        self.verify_head_with_deadline(project_id, pr, expected, client.deadline())
            .await
            .map(|_| ())
    }

    pub(crate) async fn verify_head_with_deadline(
        &self,
        project_id: &str,
        pr: &PullRequest,
        expected: &CommitId,
        deadline: PrRequestDeadline,
    ) -> Result<String, PrError> {
        let client = self.client()?;
        if let Some(fork_repo) = pr.fork_source_repository_id.as_deref()
            && !fork_repo.eq_ignore_ascii_case(&pr.repository.id)
        {
            return Err(PrError::new(
                PrReason::ScopeUnverified,
                "pull request comes from a fork repository whose source head cannot be verified locally",
            ));
        }
        let pr_source = pr.source_commit_id.as_deref().ok_or_else(|| {
            PrError::new(
                PrReason::StaleSource,
                "pull request does not report a current source commit",
            )
        })?;
        if !pr_source.eq_ignore_ascii_case(expected.as_str()) {
            return Err(PrError::new(
                PrReason::StaleSource,
                format!(
                    "pull request source commit is {pr_source}, expected {}",
                    expected.as_str()
                ),
            ));
        }
        let source_ref = pr.source_ref_name.as_deref().ok_or_else(|| {
            PrError::new(
                PrReason::StaleSource,
                "pull request does not report a source branch",
            )
        })?;
        let short = source_ref.trim_start_matches("refs/heads/");
        let refs = client
            .list_refs(project_id, &pr.repository.id, Some(short), deadline)
            .await
            .map_err(PrError::from)?;
        let branch = refs
            .into_iter()
            .find(|branch| branch.ref_name == source_ref)
            .ok_or_else(|| {
                PrError::new(
                    PrReason::StaleSource,
                    format!("source branch {source_ref} no longer exists"),
                )
            })?;
        let branch_sha = observed_commit_id(&branch.object_id, "branch objectId")?;
        if !branch_sha.eq_ignore_ascii_case(expected.as_str()) {
            return Err(PrError::new(
                PrReason::StaleSource,
                format!(
                    "source branch head is {branch_sha}, expected {}",
                    expected.as_str()
                ),
            ));
        }
        Ok(branch_sha)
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

async fn transition(
    client: &Arc<dyn PullRequestClient>,
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
    required_status: &str,
    target_status: &str,
    deadline: PrRequestDeadline,
) -> Result<Write<PullRequest>, PrError> {
    let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
    let current = client
        .get_pull_request(project_id, repository_id, pull_request_id, deadline.clone())
        .await
        .map_err(PrError::from)
        .map_err(not_applied)?;
    let current = detail(current, project_id, repository_id).map_err(not_applied)?;
    if current.status.as_deref() != Some(required_status) {
        return Err(not_applied(PrError::new(
            PrReason::InvalidTransition,
            format!("only a {required_status} pull request can become {target_status}"),
        )));
    }

    let patch = PullRequestPatch {
        status: Some(target_status.to_string()),
        ..PullRequestPatch::default()
    };
    let written = client
        .update_pull_request(project_id, repository_id, pull_request_id, &patch, deadline)
        .await;
    match written {
        Ok(PrMutation::Applied(updated)) => {
            let updated = detail(updated, project_id, repository_id)
                .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied))?;
            if updated.pull_request_id as i64 != pull_request_id {
                return Err(PrError::new(
                    PrReason::UpstreamRejected,
                    "Azure DevOps described a different pull request than the one updated",
                )
                .with_write_outcome(PrWriteOutcome::Applied));
            }
            match updated.status.as_deref() {
                Some(status) if status == target_status => Ok(Write::applied(updated)),
                Some(_) => Err(PrError::new(
                    PrReason::UpstreamRejected,
                    format!("the pull request did not become {target_status}"),
                )
                .with_write_outcome(PrWriteOutcome::Applied)),
                None => Err(PrError::new(
                    PrReason::WriteResultUnavailable,
                    "Azure DevOps accepted the status change but did not report the new status",
                )
                .with_hint("Read the pull request by ID to confirm its status.")
                .with_write_outcome(PrWriteOutcome::Applied)),
            }
        }
        Ok(PrMutation::AppliedWithoutResult) => Err(PrError::new(
            PrReason::WriteResultUnavailable,
            "Azure DevOps accepted the status change but did not describe the pull request",
        )
        .with_hint("Read the pull request by ID to confirm its status.")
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
                mapped.with_hint(format!(
                    "Do not repeat the status change. Read pull request #{pull_request_id} and check its status before acting again."
                ))
            } else {
                mapped
            })
        }
    }
}
