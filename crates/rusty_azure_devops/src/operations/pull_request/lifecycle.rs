//! Lifecycle use cases: `abandon_pull_request`, `reactivate_pull_request`,
//! `set_pull_request_draft`, `set_pull_request_auto_complete` and
//! `complete_pull_request`.

use std::sync::Arc;

use azure_devops_client::pull_request::{
    CompletePullRequest, PrClientErrorKind, PrMutation, PrRequestDeadline,
    PullRequestAutoCompletePatch, PullRequestClient, PullRequestCompletionOptionsPatch,
    PullRequestPatch,
};

use super::checks::evaluate_checks;
use super::comments::authenticated_guid;
use super::queries::detail;
use super::{PullRequestOperations, resolve_scope};

use crate::domain::pull_request::{
    AbandonPullRequestParams, AutoCompleteState, CommitId, CompletePullRequestParams,
    CompletionReceipt, CompletionState, PrError, PrReason, PrWriteOutcome, PullRequest,
    ReactivatePullRequestParams, ReadinessState, SetPullRequestAutoCompleteParams,
    SetPullRequestDraftParams, Write, observed_commit_id, validated_pull_request_id,
    validated_selector,
};

const FUTURE_PUSH_NOTE: &str = "Auto-complete stays armed and can merge future pushes to the source branch as soon as all policies pass.";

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

    /// Publish a draft pull request (`draft=false`) or convert an active
    /// published pull request back to draft (`draft=true`).
    pub async fn set_pull_request_draft(
        &self,
        params: SetPullRequestDraftParams,
    ) -> Result<Write<PullRequest>, PrError> {
        self.with_operation("set_pull_request_draft", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;

            let client = self.client().map_err(not_applied)?;
            if !client.capabilities().draft_toggle {
                return Err(not_applied(PrError::new(
                    PrReason::UnsupportedOperation,
                    "this API profile has no verified draft toggle payload",
                )));
            }

            let (project_id, repository_id) = resolve_scope(
                client,
                &project_selector,
                &repository_selector,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;

            let current = client
                .get_pull_request(&project_id, &repository_id, pull_request_id, deadline.clone())
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            let current = detail(current, &project_id, &repository_id).map_err(not_applied)?;
            if current.status.as_deref() != Some("active") {
                return Err(not_applied(PrError::new(
                    PrReason::InvalidTransition,
                    "only an active pull request can change draft state",
                )));
            }
            if params.draft && current.auto_complete_set_by.is_some() {
                return Err(not_applied(
                    PrError::new(
                        PrReason::InvalidTransition,
                        "cannot convert a pull request to draft while auto-complete is enabled",
                    )
                    .with_hint(
                        "Disable auto-complete explicitly with set_pull_request_auto_complete before converting to draft.",
                    ),
                ));
            }
            if current.is_draft == Some(params.draft) {
                return Ok(Write::unchanged(current));
            }

            let patch = PullRequestPatch {
                is_draft: Some(params.draft),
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
                    if updated.pull_request_id as i64 != pull_request_id {
                        return Err(PrError::new(
                            PrReason::UpstreamRejected,
                            "Azure DevOps described a different pull request than the one updated",
                        )
                        .with_write_outcome(PrWriteOutcome::Applied));
                    }
                    match updated.is_draft {
                        Some(draft) if draft == params.draft => Ok(Write::applied(updated)),
                        Some(_) => Err(PrError::new(
                            PrReason::UpstreamRejected,
                            "the pull request draft state did not change as requested",
                        )
                        .with_write_outcome(PrWriteOutcome::Applied)),
                        None => Err(PrError::new(
                            PrReason::WriteResultUnavailable,
                            "Azure DevOps accepted the draft change but did not report isDraft",
                        )
                        .with_hint("Read the pull request by ID to confirm its draft state.")
                        .with_write_outcome(PrWriteOutcome::Applied)),
                    }
                }
                Ok(PrMutation::AppliedWithoutResult) => Err(PrError::new(
                    PrReason::WriteResultUnavailable,
                    "Azure DevOps accepted the draft change but did not describe the pull request",
                )
                .with_hint("Read the pull request by ID to confirm its draft state.")
                .with_write_outcome(PrWriteOutcome::Applied)),
                Err(error) if error.kind() == PrClientErrorKind::Conflict => Err(not_applied(
                    PrError::new(
                        PrReason::RevisionConflict,
                        "Azure DevOps reports that the pull request changed since it was read",
                    ),
                )),
                Err(error) => {
                    let unknown = error.write_outcome()
                        == Some(azure_devops_client::pull_request::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    Err(if unknown {
                        mapped.with_hint(format!(
                            "Do not repeat the draft change blindly. Read pull request #{pull_request_id} before acting again."
                        ))
                    } else {
                        mapped
                    })
                }
            }
        })
        .await
    }

    /// Enable or disable auto-complete for the authenticated user, and verify
    /// the stored setting by reading back the pull request.
    pub async fn set_pull_request_auto_complete(
        &self,
        params: SetPullRequestAutoCompleteParams,
    ) -> Result<Write<AutoCompleteState>, PrError> {
        self.with_operation("set_pull_request_auto_complete", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;

            let enable_inputs = if params.enabled {
                let strategy = params.strategy.ok_or_else(|| {
                    not_applied(PrError::invalid_input(
                        "strategy",
                        "is required when enabling auto-complete",
                    ))
                })?;
                let raw_commit = params.expected_source_commit.as_deref().ok_or_else(|| {
                    not_applied(PrError::invalid_input(
                        "expected_source_commit",
                        "is required when enabling auto-complete",
                    ))
                })?;
                let expected_commit =
                    CommitId::parse(raw_commit, "expected_source_commit").map_err(not_applied)?;
                Some((strategy, expected_commit))
            } else {
                if params.strategy.is_some() {
                    return Err(not_applied(PrError::invalid_input(
                        "strategy",
                        "must not be provided when disabling auto-complete",
                    )));
                }
                if params.expected_source_commit.is_some() {
                    return Err(not_applied(PrError::invalid_input(
                        "expected_source_commit",
                        "must not be provided when disabling auto-complete",
                    )));
                }
                None
            };

            if params.confirm != Some(true) {
                return Err(not_applied(PrError::new(
                    PrReason::ConfirmationRequired,
                    "configuring pull request auto-complete requires confirm=true",
                )));
            }

            let client = self.client().map_err(not_applied)?;
            let capabilities = client.capabilities();
            if params.enabled && !capabilities.auto_complete_enable {
                return Err(not_applied(PrError::new(
                    PrReason::UnsupportedOperation,
                    "this API profile has no verified auto-complete enable payload",
                )));
            }
            if !params.enabled && capabilities.auto_complete_clear.is_none() {
                return Err(not_applied(PrError::new(
                    PrReason::UnsupportedOperation,
                    "this API profile has no verified auto-complete clear encoding",
                )));
            }

            let (project_id, repository_id) = resolve_scope(
                client,
                &project_selector,
                &repository_selector,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;

            let caller_id = if params.enabled {
                Some(
                    authenticated_guid(client, deadline.clone())
                        .await
                        .map_err(not_applied)?,
                )
            } else {
                None
            };

            let current = client
                .get_pull_request(&project_id, &repository_id, pull_request_id, deadline.clone())
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            let current = detail(current, &project_id, &repository_id).map_err(not_applied)?;
            if current.status.as_deref() != Some("active") {
                return Err(not_applied(PrError::new(
                    PrReason::InvalidTransition,
                    "auto-complete can only be configured on an active pull request",
                )));
            }

            let patch = if let Some((strategy, expected_commit)) = enable_inputs {
                match current.is_draft {
                    Some(false) => {}
                    Some(true) => {
                        return Err(not_applied(
                            PrError::new(
                                PrReason::InvalidTransition,
                                "cannot enable auto-complete on a draft pull request",
                            )
                            .with_hint(
                                "Publish the pull request first with set_pull_request_draft --draft=false.",
                            ),
                        ));
                    }
                    None => {
                        return Err(not_applied(PrError::new(
                            PrReason::ScopeUnverified,
                            "pull request did not report isDraft before enabling auto-complete",
                        )));
                    }
                }
                self.verify_head_with_deadline(
                    &project_id,
                    &current,
                    &expected_commit,
                    deadline.clone(),
                )
                .await
                .map_err(not_applied)?;

                let caller_id = caller_id
                    .as_deref()
                    .expect("caller_id is always resolved when enabling auto-complete");
                PullRequestPatch {
                    auto_complete: Some(Some(PullRequestAutoCompletePatch {
                        set_by_id: caller_id.to_string(),
                        completion_options: Some(PullRequestCompletionOptionsPatch {
                            merge_strategy: strategy.as_str().to_string(),
                            merge_commit_message: None,
                            delete_source_branch: false,
                            transition_work_items: false,
                            bypass_policy: false,
                        }),
                    })),
                    ..PullRequestPatch::default()
                }
            } else {
                if current.auto_complete_set_by.is_none() {
                    return Ok(Write::unchanged(AutoCompleteState {
                        pull_request_id: current.pull_request_id,
                        enabled: false,
                        auto_complete_set_by: None,
                        completion_options: current.completion_options.clone(),
                        future_push_note: None,
                        pull_request: current,
                    }));
                }
                PullRequestPatch {
                    auto_complete: Some(None),
                    ..PullRequestPatch::default()
                }
            };

            let written = client
                .update_pull_request(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    &patch,
                    deadline.clone(),
                )
                .await;
            match written {
                Ok(PrMutation::Applied(_)) | Ok(PrMutation::AppliedWithoutResult) => {}
                Err(error) if error.kind() == PrClientErrorKind::Conflict => {
                    return Err(not_applied(PrError::new(
                        PrReason::RevisionConflict,
                        "Azure DevOps reports that the pull request changed since it was read",
                    )));
                }
                Err(error) => {
                    let unknown = error.write_outcome()
                        == Some(azure_devops_client::pull_request::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    return Err(if unknown {
                        mapped.with_hint(format!(
                            "Do not repeat blindly. Read pull request #{pull_request_id} to check autoCompleteSetBy before acting again."
                        ))
                    } else {
                        mapped
                    });
                }
            }

            let readback_record = client
                .get_pull_request(&project_id, &repository_id, pull_request_id, deadline)
                .await
                .map_err(|error| {
                    PrError::new(
                        PrReason::WriteResultUnavailable,
                        format!(
                            "Azure DevOps accepted the auto-complete change, but reading back pull request #{pull_request_id} failed: {}",
                            error.detail()
                        ),
                    )
                    .with_hint("Read the pull request by ID to verify its effective auto-complete setting.")
                    .with_write_outcome(PrWriteOutcome::Applied)
                })?;
            let readback = detail(readback_record, &project_id, &repository_id)
                .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied))?;
            if readback.pull_request_id as i64 != pull_request_id {
                return Err(PrError::new(
                    PrReason::UpstreamRejected,
                    "Azure DevOps described a different pull request on auto-complete readback",
                )
                .with_write_outcome(PrWriteOutcome::Applied));
            }

            if params.enabled {
                let caller_id = caller_id
                    .as_deref()
                    .expect("caller_id is always resolved when enabling auto-complete");
                let strategy = params
                    .strategy
                    .expect("strategy is always present when enabling auto-complete");
                let Some(ref set_by) = readback.auto_complete_set_by else {
                    return Err(PrError::new(
                        PrReason::UpstreamRejected,
                        "Azure DevOps accepted the update, but auto-complete was not set on readback",
                    )
                    .with_hint("Read the pull request by ID to inspect autoCompleteSetBy.")
                    .with_write_outcome(PrWriteOutcome::Applied));
                };
                if !set_by.id.eq_ignore_ascii_case(caller_id) {
                    return Err(PrError::new(
                        PrReason::UpstreamRejected,
                        format!(
                            "autoCompleteSetBy on readback is {}, expected caller {caller_id}",
                            set_by.id
                        ),
                    )
                    .with_write_outcome(PrWriteOutcome::Applied));
                }
                if let Some(observed_strategy) = readback
                    .completion_options
                    .as_ref()
                    .and_then(|opts| opts.merge_strategy.as_deref())
                    && !observed_strategy.eq_ignore_ascii_case(strategy.as_str())
                {
                    return Err(PrError::new(
                        PrReason::UpstreamRejected,
                        format!(
                            "completionOptions.mergeStrategy on readback is {observed_strategy}, expected {}",
                            strategy.as_str()
                        ),
                    )
                    .with_write_outcome(PrWriteOutcome::Applied));
                }

                Ok(Write::applied(AutoCompleteState {
                    pull_request_id: readback.pull_request_id,
                    enabled: true,
                    auto_complete_set_by: readback.auto_complete_set_by.clone(),
                    completion_options: readback.completion_options.clone(),
                    future_push_note: Some(FUTURE_PUSH_NOTE.to_string()),
                    pull_request: readback,
                }))
            } else {
                if readback.auto_complete_set_by.is_some() {
                    return Err(PrError::new(
                        PrReason::UpstreamRejected,
                        "Azure DevOps accepted the update, but auto-complete is still enabled on readback",
                    )
                    .with_hint("Read the pull request by ID or clear auto-complete in the web interface.")
                    .with_write_outcome(PrWriteOutcome::Applied));
                }

                Ok(Write::applied(AutoCompleteState {
                    pull_request_id: readback.pull_request_id,
                    enabled: false,
                    auto_complete_set_by: None,
                    completion_options: readback.completion_options.clone(),
                    future_push_note: None,
                    pull_request: readback,
                }))
            }
        })
        .await
    }

    /// Complete a published active pull request after verifying confirmation,
    /// disabled auto-complete, clean merge readiness (`no_known_blockers`),
    /// and a fresh source head check immediately prior to dispatching one PATCH.
    pub async fn complete_pull_request(
        &self,
        params: CompletePullRequestParams,
    ) -> Result<Write<CompletionReceipt>, PrError> {
        self.with_operation("complete_pull_request", |deadline| async move {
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
            let merge_message = match params.merge_message {
                Some(message) => {
                    if message.trim().is_empty() {
                        return Err(not_applied(PrError::invalid_input(
                            "merge_message",
                            "must not be blank when provided",
                        )));
                    }
                    if message.chars().count() > 4000 {
                        return Err(not_applied(PrError::invalid_input(
                            "merge_message",
                            "must be at most 4000 characters",
                        )));
                    }
                    Some(message)
                }
                None => None,
            };
            if params.confirm != Some(true) {
                return Err(not_applied(PrError::new(
                    PrReason::ConfirmationRequired,
                    "completing a pull request requires confirm=true",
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

            let current = client
                .get_pull_request(&project_id, &repository_id, pull_request_id, deadline.clone())
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            let current = detail(current, &project_id, &repository_id).map_err(not_applied)?;
            if current.status.as_deref() != Some("active") {
                return Err(not_applied(PrError::new(
                    PrReason::InvalidTransition,
                    "only an active pull request can be completed",
                )));
            }
            match current.is_draft {
                Some(false) => {}
                Some(true) => {
                    return Err(not_applied(
                        PrError::new(
                            PrReason::InvalidTransition,
                            "cannot complete a draft pull request",
                        )
                        .with_hint(
                            "Publish the pull request first with set_pull_request_draft --draft=false.",
                        ),
                    ));
                }
                None => {
                    return Err(not_applied(PrError::new(
                        PrReason::ScopeUnverified,
                        "pull request did not report isDraft before completion",
                    )));
                }
            }
            if current.auto_complete_set_by.is_some() {
                return Err(not_applied(
                    PrError::new(
                        PrReason::InvalidTransition,
                        "cannot complete a pull request manually while auto-complete is enabled",
                    )
                    .with_hint(
                        "Disable auto-complete explicitly with set_pull_request_auto_complete before completing manually.",
                    ),
                ));
            }

            let (checks, checked_pr) = evaluate_checks(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;
            match checks.readiness.state {
                ReadinessState::NoKnownBlockers => {}
                ReadinessState::Blocked => {
                    let detail_msg = if checks.readiness.blockers.is_empty() {
                        "merge readiness is blocked".to_string()
                    } else {
                        checks.readiness.blockers.join("; ")
                    };
                    let reason = if checks.merge_status.as_deref() == Some("conflicts") {
                        PrReason::MergeConflict
                    } else {
                        PrReason::PolicyBlocked
                    };
                    return Err(not_applied(PrError::new(reason, detail_msg)));
                }
                ReadinessState::Unknown => {
                    let detail_msg = if checks.readiness.unknowns.is_empty() {
                        "merge readiness is unknown; required check evidence is incomplete"
                            .to_string()
                    } else {
                        checks.readiness.unknowns.join("; ")
                    };
                    return Err(not_applied(PrError::new(
                        PrReason::ChecksIncomplete,
                        detail_msg,
                    )));
                }
                ReadinessState::Pending => {
                    let detail_msg = if checks.readiness.pending.is_empty() {
                        "required checks are still pending".to_string()
                    } else {
                        checks.readiness.pending.join("; ")
                    };
                    return Err(not_applied(PrError::new(
                        PrReason::ChecksIncomplete,
                        detail_msg,
                    )));
                }
            }

            // Re-check live PR and both branch heads immediately before dispatching PATCH.
            let latest_record = client
                .get_pull_request(&project_id, &repository_id, pull_request_id, deadline.clone())
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            let latest = detail(latest_record, &project_id, &repository_id).map_err(not_applied)?;
            if latest.status.as_deref() != Some("active")
                || latest.is_draft != Some(false)
                || latest.auto_complete_set_by.is_some()
            {
                return Err(not_applied(PrError::new(
                    PrReason::InvalidTransition,
                    "pull request state changed before completion could be dispatched",
                )));
            }
            if latest.source_commit_id.as_deref().is_none_or(|sha| !sha.eq_ignore_ascii_case(expected_commit.as_str())) {
                return Err(not_applied(PrError::new(PrReason::StaleSource, "pull request source commit changed before completion")));
            }
            if latest.merge_status != checked_pr.merge_status
                || latest.source_ref_name != checked_pr.source_ref_name
                || latest.target_ref_name != checked_pr.target_ref_name
                || latest.source_commit_id != checked_pr.source_commit_id
                || latest.target_commit_id != checked_pr.target_commit_id
                || latest.fork_source_repository_id != checked_pr.fork_source_repository_id
                || latest.repository.id != checked_pr.repository.id
            {
                return Err(not_applied(PrError::new(
                    PrReason::ChecksIncomplete,
                    "pull request merge status, branch identity or commits changed after checks",
                )));
            }
            self.verify_heads_with_deadline(&project_id, &latest, &expected_commit, true, deadline.clone())
                .await
                .map_err(not_applied)?;

            let request = CompletePullRequest {
                expected_source_commit: expected_commit.as_str().to_string(),
                completion_options: PullRequestCompletionOptionsPatch {
                    merge_strategy: params.strategy.as_str().to_string(),
                    merge_commit_message: merge_message,
                    delete_source_branch: false,
                    transition_work_items: false,
                    bypass_policy: false,
                },
            };

            match client
                .complete_pull_request(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    &request,
                    deadline,
                )
                .await
            {
                Ok(PrMutation::Applied(updated)) => {
                    let updated = detail(updated, &project_id, &repository_id)
                        .map_err(|error| error.with_write_outcome(PrWriteOutcome::Applied))?;
                    if updated.pull_request_id as i64 != pull_request_id {
                        return Err(PrError::new(
                            PrReason::UpstreamRejected,
                            "Azure DevOps described a different pull request than the one completed",
                        )
                        .with_write_outcome(PrWriteOutcome::Applied));
                    }
                    let (state, note) = classify_completion(&updated);
                    Ok(Write::applied(CompletionReceipt {
                        pull_request_id: updated.pull_request_id,
                        expected_source_commit: expected_commit.as_str().to_string(),
                        state,
                        pr_status: updated.status.clone(),
                        merge_status: updated.merge_status.clone(),
                        merge_commit_id: updated.merge_commit_id.clone(),
                        note,
                        pull_request: updated,
                    }))
                }
                Ok(PrMutation::AppliedWithoutResult) => Err(PrError::new(
                    PrReason::WriteResultUnavailable,
                    "Azure DevOps accepted completion but did not describe the pull request",
                )
                .with_hint(format!(
                    "Read pull request #{pull_request_id} with get_pull_request to verify whether the merge completed or failed."
                ))
                .with_write_outcome(PrWriteOutcome::Applied)),
                Err(error) if error.kind() == PrClientErrorKind::Conflict => Err(not_applied(
                    PrError::new(
                        PrReason::RevisionConflict,
                        "Azure DevOps reports that the pull request changed since it was read",
                    ),
                )),
                Err(error) => {
                    let unknown = error.write_outcome()
                        == Some(azure_devops_client::pull_request::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    Err(if unknown {
                        mapped.with_hint(format!(
                            "Do not repeat completion blindly. Read pull request #{pull_request_id} with get_pull_request to check its status and mergeStatus."
                        ))
                    } else {
                        mapped
                    })
                }
            }
        })
        .await
    }

    pub(crate) async fn verify_head_with_deadline(
        &self,
        project_id: &str,
        pr: &PullRequest,
        expected: &CommitId,
        deadline: PrRequestDeadline,
    ) -> Result<String, PrError> {
        self.verify_heads_with_deadline(project_id, pr, expected, false, deadline)
            .await
    }

    async fn verify_heads_with_deadline(
        &self,
        project_id: &str,
        pr: &PullRequest,
        expected: &CommitId,
        verify_target: bool,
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
            .list_refs(
                project_id,
                &pr.repository.id,
                if verify_target { None } else { Some(short) },
                deadline,
            )
            .await
            .map_err(PrError::from)?;
        let branch = refs
            .iter()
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
        if verify_target {
            let target_ref = pr.target_ref_name.as_deref().ok_or_else(|| {
                PrError::new(
                    PrReason::ChecksIncomplete,
                    "pull request target branch is unavailable",
                )
            })?;
            let target_commit = pr.target_commit_id.as_deref().ok_or_else(|| {
                PrError::new(
                    PrReason::ChecksIncomplete,
                    "pull request target commit is unavailable",
                )
            })?;
            let target = refs
                .iter()
                .find(|branch| branch.ref_name == target_ref)
                .ok_or_else(|| {
                    PrError::new(PrReason::ChecksIncomplete, "target branch no longer exists")
                })?;
            let target_sha = observed_commit_id(&target.object_id, "branch objectId")?;
            if !target_sha.eq_ignore_ascii_case(target_commit) {
                return Err(PrError::new(
                    PrReason::ChecksIncomplete,
                    "target branch head changed after checks",
                ));
            }
        }
        Ok(branch_sha)
    }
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

fn classify_completion(pr: &PullRequest) -> (CompletionState, Option<String>) {
    if pr.status.as_deref() == Some("completed") {
        return (CompletionState::Completed, None);
    }
    match pr.merge_status.as_deref() {
        Some("conflicts") | Some("rejectedByPolicy") | Some("failure") => (
            CompletionState::Failed,
            Some(format!(
                "Pull request completion failed with mergeStatus={}. Reconcile with get_pull_request.",
                pr.merge_status.as_deref().unwrap_or("unknown")
            )),
        ),
        _ => (
            CompletionState::Pending,
            Some(
                "Completion was accepted and is merging asynchronously. Reconcile with get_pull_request without polling indefinitely."
                    .to_string(),
            ),
        ),
    }
}
