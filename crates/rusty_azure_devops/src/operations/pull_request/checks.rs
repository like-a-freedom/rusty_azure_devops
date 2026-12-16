//! Merge readiness evaluation use case: `get_pull_request_checks`.

use std::sync::Arc;

use azure_devops_client::pull_request as port;

use super::queries::detail;
use super::{PullRequestOperations, resolve_project, resolve_repository};
use crate::domain::pull_request::{
    CheckStatus, Checks, Evidence, GetPullRequestChecksParams, PolicyEvaluation, PrError,
    PullRequest, SourceError, StatusFreshness, StatusRequirement, classify, observed_commit_id,
    validated_pull_request_id, validated_selector,
};

impl PullRequestOperations {
    /// Evaluate merge readiness across PR state, live branch heads, PR statuses,
    /// and CodeReview policy evaluations.
    pub async fn get_pull_request_checks(
        &self,
        params: GetPullRequestChecksParams,
    ) -> Result<Checks, PrError> {
        self.with_operation("get_pull_request_checks", |deadline| async move {
            let project_selector = validated_selector(&params.project, "project")?;
            let repository_selector = validated_selector(&params.repository, "repository")?;
            let pull_request_id = validated_pull_request_id(params.pull_request_id)?;

            let client = self.client()?;
            let project = resolve_project(client, &project_selector, deadline.clone()).await?;
            let resolved =
                resolve_repository(client, &project, &repository_selector, deadline.clone())
                    .await?;
            let project_id = resolved.project.id;
            let repository_id = resolved.repository.id;

            let pr_raw = client
                .get_pull_request(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    deadline.clone(),
                )
                .await
                .map_err(PrError::from)?;
            let supports_iterations = pr_raw.supports_iterations;
            let pr = detail(pr_raw, &project_id, &repository_id)?;

            let artifact_id =
                format!("vstfs:///CodeReview/CodeReviewId/{project_id}/{pull_request_id}");

            let (statuses_res, policy_res, head_res) = tokio::join!(
                client.list_pull_request_statuses(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    deadline.clone(),
                ),
                client.list_policy_evaluations(&project_id, &artifact_id, deadline.clone()),
                check_heads(client, &project_id, &pr, deadline.clone()),
            );

            let (head_stable, head_note, head_error) = head_res;

            let mut source_errors = Vec::new();
            if let Some(err) = head_error {
                source_errors.push(err);
            }

            let (policy_evaluations, policy_evaluations_error) = match policy_res {
                Ok(evals) => (evals.into_iter().map(convert_policy_eval).collect(), None),
                Err(error) => {
                    let mapped = PrError::from(error);
                    let src_err = SourceError {
                        source: "policy_evaluations".to_string(),
                        reason: mapped.reason,
                        detail: mapped.detail,
                    };
                    source_errors.push(src_err.clone());
                    (Vec::new(), Some(src_err))
                }
            };

            let (raw_statuses, statuses_error) = match statuses_res {
                Ok(list) => (list, None),
                Err(error) => {
                    let mapped = PrError::from(error);
                    let src_err = SourceError {
                        source: "statuses".to_string(),
                        reason: mapped.reason,
                        detail: mapped.detail,
                    };
                    source_errors.push(src_err.clone());
                    (Vec::new(), Some(src_err))
                }
            };

            let has_iteration_statuses = raw_statuses.iter().any(|s| s.iteration_id.is_some());
            let (latest_iteration_id, iterations_error) =
                if has_iteration_statuses && supports_iterations != Some(false) {
                    match client
                        .list_pull_request_iterations(
                            &project_id,
                            &repository_id,
                            pull_request_id,
                            deadline,
                        )
                        .await
                    {
                        Ok(iterations) => {
                            let max_id = iterations
                                .into_iter()
                                .filter_map(|it| u32::try_from(it.id).ok().filter(|id| *id > 0))
                                .max();
                            (max_id, None)
                        }
                        Err(error) => {
                            let mapped = PrError::from(error);
                            let src_err = SourceError {
                                source: "iterations".to_string(),
                                reason: mapped.reason,
                                detail: mapped.detail,
                            };
                            source_errors.push(src_err.clone());
                            (None, Some(src_err))
                        }
                    }
                } else {
                    (None, None)
                };

            let mut excluded_stale_statuses = 0u32;
            let mut statuses = Vec::new();
            for status in raw_statuses {
                let iter_id = status
                    .iteration_id
                    .and_then(|id| u32::try_from(id).ok())
                    .filter(|id| *id > 0);
                let freshness = match (iter_id, latest_iteration_id) {
                    (Some(id), Some(latest)) if id < latest => {
                        excluded_stale_statuses = excluded_stale_statuses.saturating_add(1);
                        continue;
                    }
                    (Some(id), Some(latest)) if id == latest => StatusFreshness::Current,
                    _ => StatusFreshness::Unknown,
                };
                let requirement = match_status_requirement(
                    status.name.as_deref(),
                    status.genre.as_deref(),
                    &policy_evaluations,
                );
                statuses.push(CheckStatus {
                    id: status.id,
                    state: status.state,
                    description: status.description,
                    name: status.name,
                    genre: status.genre,
                    iteration_id: iter_id,
                    freshness,
                    requirement,
                    target_url: status.target_url,
                });
            }

            let evidence = Evidence {
                pr_status: pr.status.clone(),
                is_draft: pr.is_draft,
                merge_status: pr.merge_status.clone(),
                head_stable,
                head_note,
                statuses_error: statuses_error.clone(),
                policy_evaluations_error: policy_evaluations_error.clone(),
                iterations_error,
                policy_evaluations: policy_evaluations.clone(),
            };
            let readiness = classify(&evidence);

            Ok(Checks {
                pull_request_id: pr.pull_request_id,
                state: readiness.state,
                readiness,
                pr_status: pr.status,
                is_draft: pr.is_draft,
                merge_status: pr.merge_status,
                source_commit_id: pr.source_commit_id,
                target_commit_id: pr.target_commit_id,
                head_stable,
                latest_iteration_id,
                excluded_stale_statuses,
                statuses,
                policy_evaluations,
                statuses_error,
                policy_evaluations_error,
                source_errors,
            })
        })
        .await
    }
}

async fn check_heads(
    client: &Arc<dyn port::PullRequestClient>,
    project_id: &str,
    pr: &PullRequest,
    deadline: port::PrRequestDeadline,
) -> (bool, Option<String>, Option<SourceError>) {
    if let Some(fork_repo) = pr.fork_source_repository_id.as_deref()
        && !fork_repo.eq_ignore_ascii_case(&pr.repository.id)
    {
        return (
            false,
            Some("pull request originates from a fork repository".to_string()),
            None,
        );
    }
    let Some(pr_source) = pr.source_commit_id.as_deref() else {
        return (
            false,
            Some("pull request source_commit_id is unavailable".to_string()),
            None,
        );
    };
    let Some(pr_target) = pr.target_commit_id.as_deref() else {
        return (
            false,
            Some("pull request target_commit_id is unavailable".to_string()),
            None,
        );
    };
    let (Some(source_ref), Some(target_ref)) =
        (pr.source_ref_name.as_deref(), pr.target_ref_name.as_deref())
    else {
        return (
            false,
            Some("pull request source or target branch ref is unavailable".to_string()),
            None,
        );
    };

    let refs = match client
        .list_refs(project_id, &pr.repository.id, None, deadline)
        .await
    {
        Ok(refs) => refs,
        Err(error) => {
            let mapped = PrError::from(error);
            let src_err = SourceError {
                source: "refs".to_string(),
                reason: mapped.reason,
                detail: mapped.detail.clone(),
            };
            return (
                false,
                Some(format!(
                    "live branch heads could not be verified: {}",
                    mapped.detail
                )),
                Some(src_err),
            );
        }
    };

    let find_sha = |ref_name: &str| -> Result<String, String> {
        let branch = refs
            .iter()
            .find(|b| b.ref_name == ref_name)
            .ok_or_else(|| format!("branch {ref_name} was not found"))?;
        observed_commit_id(&branch.object_id, "branch objectId").map_err(|e| e.detail)
    };

    let live_source = match find_sha(source_ref) {
        Ok(sha) => sha,
        Err(msg) => return (false, Some(msg), None),
    };
    if !live_source.eq_ignore_ascii_case(pr_source) {
        return (
            false,
            Some(format!(
                "source branch {source_ref} moved to {live_source} after pull request evaluated {pr_source}"
            )),
            None,
        );
    }

    let live_target = match find_sha(target_ref) {
        Ok(sha) => sha,
        Err(msg) => return (false, Some(msg), None),
    };
    if !live_target.eq_ignore_ascii_case(pr_target) {
        return (
            false,
            Some(format!(
                "target branch {target_ref} moved to {live_target} after pull request evaluated {pr_target}"
            )),
            None,
        );
    }

    (true, None, None)
}

fn convert_policy_eval(raw: port::PolicyEvaluation) -> PolicyEvaluation {
    let status_name = extract_string_field(&raw.settings, &raw.context, "statusName");
    let status_genre = extract_string_field(&raw.settings, &raw.context, "statusGenre");
    PolicyEvaluation {
        evaluation_id: raw.evaluation_id,
        configuration_id: raw.configuration_id,
        policy_type_id: raw.policy_type_id,
        policy_type_name: raw.policy_type_name,
        status: raw.status,
        is_enabled: raw.is_enabled,
        is_blocking: raw.is_blocking,
        details_url: raw.details_url,
        context: raw.context,
        status_name,
        status_genre,
    }
}

fn extract_string_field(
    settings: &Option<serde_json::Value>,
    context: &Option<serde_json::Value>,
    key: &str,
) -> Option<String> {
    settings
        .as_ref()
        .and_then(|value| value.get(key))
        .and_then(|value| value.as_str())
        .or_else(|| {
            context
                .as_ref()
                .and_then(|value| value.get(key))
                .and_then(|value| value.as_str())
        })
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn match_status_requirement(
    name: Option<&str>,
    genre: Option<&str>,
    evaluations: &[PolicyEvaluation],
) -> StatusRequirement {
    let Some(name) = name.filter(|s| !s.trim().is_empty()) else {
        return StatusRequirement::Unknown;
    };
    let matching: Vec<&PolicyEvaluation> = evaluations
        .iter()
        .filter(|eval| {
            let Some(eval_name) = eval.status_name.as_deref() else {
                return false;
            };
            if !eval_name.eq_ignore_ascii_case(name) {
                return false;
            }
            match (eval.status_genre.as_deref(), genre) {
                (Some(eg), Some(sg)) => eg.eq_ignore_ascii_case(sg),
                (None, _) => true,
                (Some(_), None) => false,
            }
        })
        .collect();
    if matching.is_empty() {
        return StatusRequirement::Unknown;
    }
    if matching
        .iter()
        .any(|eval| eval.is_enabled == Some(true) && eval.is_blocking == Some(true))
    {
        StatusRequirement::Required
    } else if matching
        .iter()
        .all(|eval| eval.is_blocking == Some(false) || eval.is_enabled == Some(false))
    {
        StatusRequirement::Optional
    } else {
        StatusRequirement::Unknown
    }
}
