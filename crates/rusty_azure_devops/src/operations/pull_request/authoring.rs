//! Authoring use cases: `create_pull_request`.
//!
//! A create is one POST. Everything that can be checked before it is checked
//! first (branches, duplicate pair), and nothing is ever retried or
//! "repaired" after it. A lost response is reported as an unknown outcome
//! with the exact recovery search to run.

use azure_devops_client::pull_request::{
    NewPullRequest, PrClientErrorKind, PrMutation, PullRequestPatch, PullRequestSearch,
    PullRequestSearchStatus,
};

use super::queries::detail;
use super::{PullRequestOperations, resolve_project, resolve_repository};

use crate::domain::pull_request::{
    CreatePullRequestParams, PrError, PrReason, PrWriteOutcome, PullRequest,
    UpdatePullRequestParams, Write, normalized_branch_ref, validated_description,
    validated_pull_request_id, validated_selector, validated_title,
};

impl PullRequestOperations {
    /// Create a pull request between two existing branches of one repository.
    ///
    /// The source and target branches must exist and no active pull request
    /// may already connect the pair. The write is dispatched once.
    pub async fn create_pull_request(
        &self,
        params: CreatePullRequestParams,
    ) -> Result<Write<PullRequest>, PrError> {
        self.with_operation("create_pull_request", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let source = normalized_branch_ref(&params.source, "source").map_err(not_applied)?;
            let target = normalized_branch_ref(&params.target, "target").map_err(not_applied)?;
            if source == target {
                return Err(not_applied(PrError::invalid_input(
                    "target",
                    "must differ from the source branch",
                )));
            }
            let title = validated_title(&params.title).map_err(not_applied)?;
            let description = params
                .description
                .as_deref()
                .map(validated_description)
                .transpose()
                .map_err(not_applied)?;
            let is_draft = params.draft.unwrap_or(false);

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

            for (field, ref_name) in [("source", &source), ("target", &target)] {
                let short = ref_name.trim_start_matches("refs/heads/");
                let refs = client
                    .list_refs(&project_id, &repository_id, Some(short), deadline.clone())
                    .await
                    .map_err(PrError::from)
                    .map_err(not_applied)?;
                if !refs.iter().any(|branch| &branch.ref_name == ref_name) {
                    return Err(not_applied(PrError::new(
                        PrReason::NotFound,
                        format!("the {field} branch {ref_name} does not exist in this repository"),
                    )));
                }
            }

            let existing = client
                .list_pull_requests(
                    &project_id,
                    &PullRequestSearch {
                        repository_id: Some(repository_id.clone()),
                        status: PullRequestSearchStatus::Active,
                        creator_id: None,
                        reviewer_id: None,
                        source_ref_name: Some(source.clone()),
                        target_ref_name: Some(target.clone()),
                        skip: 0,
                        top: 50,
                    },
                    deadline.clone(),
                )
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            if let Some(duplicate) = existing.iter().find(|candidate| {
                candidate.source_ref_name.as_deref() == Some(source.as_str())
                    && candidate.target_ref_name.as_deref() == Some(target.as_str())
            }) {
                return Err(duplicate_error(duplicate.id));
            }

            let written = client
                .create_pull_request(
                    &project_id,
                    &repository_id,
                    &NewPullRequest {
                        title,
                        source_ref_name: source.clone(),
                        target_ref_name: target.clone(),
                        description,
                        is_draft,
                    },
                    deadline,
                )
                .await;
            match written {
                Ok(PrMutation::Applied(created)) => detail(created, &project_id, &repository_id)
                    .map(Write::applied)
                    .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied)),
                Ok(PrMutation::AppliedWithoutResult) => Err(PrError::new(
                    PrReason::WriteResultUnavailable,
                    "Azure DevOps accepted the pull request but did not describe it",
                )
                .with_hint(recovery_hint(&source, &target))
                .with_write_outcome(PrWriteOutcome::Applied)),
                Err(error) if error.kind() == PrClientErrorKind::Conflict => Err(PrError::new(
                    PrReason::DuplicatePullRequest,
                    "Azure DevOps reports an active pull request for this branch pair",
                )
                .with_write_outcome(PrWriteOutcome::NotApplied)),
                Err(error) => {
                    let unknown = error.write_outcome()
                        == Some(azure_devops_client::pull_request::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    Err(if unknown {
                        mapped.with_hint(recovery_hint(&source, &target))
                    } else {
                        mapped
                    })
                }
            }
        })
        .await
    }

    /// Edit the title, description or target branch of an active pull request.
    ///
    /// Only supplied fields are sent. The source branch is immutable and the
    /// write is dispatched once.
    pub async fn update_pull_request(
        &self,
        params: UpdatePullRequestParams,
    ) -> Result<Write<PullRequest>, PrError> {
        self.with_operation("update_pull_request", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            if params.title.is_none() && params.description.is_none() && params.target.is_none() {
                return Err(not_applied(PrError::invalid_input(
                    "changes",
                    "must supply at least one of title, description or target",
                )));
            }
            let title = params
                .title
                .as_deref()
                .map(validated_title)
                .transpose()
                .map_err(not_applied)?;
            let description = params
                .description
                .as_deref()
                .map(validated_description)
                .transpose()
                .map_err(not_applied)?;
            let mut target = params
                .target
                .as_deref()
                .map(|value| normalized_branch_ref(value, "target"))
                .transpose()
                .map_err(not_applied)?;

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

            let current = client
                .get_pull_request(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    deadline.clone(),
                )
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            let current = detail(current, &project_id, &repository_id).map_err(not_applied)?;
            if current.status.as_deref() != Some("active") {
                return Err(not_applied(PrError::new(
                    PrReason::InvalidTransition,
                    "only an active pull request can be edited",
                )));
            }
            if let Some(new_target) = target.clone() {
                if current.source_ref_name.as_deref() == Some(new_target.as_str()) {
                    return Err(not_applied(PrError::invalid_input(
                        "target",
                        "must differ from the source branch",
                    )));
                }
                if current.target_ref_name.as_deref() == Some(new_target.as_str()) {
                    if title.is_none() && description.is_none() {
                        return Err(not_applied(PrError::invalid_input(
                            "target",
                            "must differ from the current target branch",
                        )));
                    }
                    // A retarget to the current branch is a no-op; omit it so
                    // the PATCH carries only the changes that matter.
                    target = None;
                } else {
                    let short = new_target.trim_start_matches("refs/heads/");
                    let refs = client
                        .list_refs(&project_id, &repository_id, Some(short), deadline.clone())
                        .await
                        .map_err(PrError::from)
                        .map_err(not_applied)?;
                    if !refs.iter().any(|branch| branch.ref_name == new_target) {
                        return Err(not_applied(PrError::new(
                            PrReason::NotFound,
                            format!(
                                "the target branch {new_target} does not exist in this repository"
                            ),
                        )));
                    }
                }
            }

            let patch = PullRequestPatch {
                title,
                description,
                target_ref_name: target,
                ..PullRequestPatch::default()
            };
            let written = client
                .update_pull_request(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    &patch,
                    deadline,
                )
                .await;
            match written {
                Ok(PrMutation::Applied(updated)) => {
                    let updated = detail(updated, &project_id, &repository_id)
                        .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied))?;
                    if let Some(status) = updated.status.as_deref()
                        && status != "active"
                    {
                        return Err(PrError::new(
                            PrReason::UpstreamRejected,
                            "the update changed the pull request status unexpectedly",
                        )
                        .with_write_outcome(PrWriteOutcome::Applied));
                    }
                    Ok(Write::applied(updated))
                }
                Ok(PrMutation::AppliedWithoutResult) => Err(PrError::new(
                    PrReason::WriteResultUnavailable,
                    "Azure DevOps accepted the update but did not describe the pull request",
                )
                .with_hint("Read the pull request by ID to confirm the stored state.")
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
                            "Do not repeat the update. Read pull request #{pull_request_id} and compare its title, description and target before editing again."
                        ))
                    } else {
                        mapped
                    })
                }
            }
        })
        .await
    }
}

fn duplicate_error(existing_id: i64) -> PrError {
    PrError::new(
        PrReason::DuplicatePullRequest,
        format!("active pull request #{existing_id} already connects these branches"),
    )
    .with_write_outcome(PrWriteOutcome::NotApplied)
}

fn recovery_hint(source: &str, target: &str) -> String {
    format!(
        "Do not repeat the create. Run list_pull_requests with source {source} and target {target} (status all) and use the pull request that matches, if any."
    )
}
