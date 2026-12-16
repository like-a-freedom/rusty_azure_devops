//! WorkItem artifact link use cases: `list_pull_request_work_items`,
//! `link_pull_request_work_item` and `unlink_pull_request_work_item`.

use azure_devops_client::pull_request as port;

use super::{PullRequestOperations, paginate, resolve_project, resolve_repository};
use crate::domain::pull_request::{
    CursorBinding, LinkPullRequestWorkItemParams, ListPullRequestWorkItemsParams, Page, PrError,
    PrReason, PrWriteOutcome, RelationState, UnlinkPullRequestWorkItemParams, WorkItemRef, Write,
    decode_cursor, page_limit, validated_pull_request_id, validated_selector,
    validated_work_item_id,
};

impl PullRequestOperations {
    /// List WorkItems associated with a pull request via the Git workitems endpoint.
    pub async fn list_pull_request_work_items(
        &self,
        params: ListPullRequestWorkItemsParams,
    ) -> Result<Page<WorkItemRef>, PrError> {
        self.with_operation("list_pull_request_work_items", |deadline| async move {
            let limit = page_limit(params.limit)?;
            let project_selector = validated_selector(&params.project, "project")?;
            let repository_selector = validated_selector(&params.repository, "repository")?;
            let pull_request_id = validated_pull_request_id(params.pull_request_id)?;

            let client = self.client()?;
            let (project_id, _, repository_id) = resolve_scope(
                client,
                &project_selector,
                &repository_selector,
                deadline.clone(),
            )
            .await?;
            let scope = scope_token(&project_id, &repository_id, pull_request_id);
            let binding = CursorBinding {
                operation: "list_pull_request_work_items",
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
                .list_pull_request_work_items(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    deadline,
                )
                .await
                .map_err(PrError::from)?;
            let items = raw
                .into_iter()
                .map(work_item_ref_from_port)
                .collect::<Result<Vec<_>, _>>()?;
            paginate(items, offset, limit, &binding)
        })
        .await
    }

    /// Explicitly link a same-project WorkItem to a pull request using a
    /// revision-guarded JSON Patch.
    pub async fn link_pull_request_work_item(
        &self,
        params: LinkPullRequestWorkItemParams,
    ) -> Result<Write<RelationState>, PrError> {
        self.with_operation("link_pull_request_work_item", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            let work_item_id =
                validated_work_item_id(params.work_item_id).map_err(not_applied)?;

            let client = self.client().map_err(not_applied)?;
            let links = self.links().map_err(not_applied)?;
            let (project_id, project_name, repository_id) = resolve_scope(
                client,
                &project_selector,
                &repository_selector,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;

            let pr = client
                .get_pull_request(&project_id, &repository_id, pull_request_id, deadline.clone())
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            let artifact_uri =
                verified_artifact_uri(&pr, &project_id, &repository_id, pull_request_id)
                    .map_err(not_applied)?;

            let snapshot = links
                .read(&project_id, work_item_id, deadline.clone())
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            verify_work_item_project(&snapshot, &project_id, &project_name).map_err(not_applied)?;

            let matches = matching_pr_relation_indices(
                &snapshot.relations,
                &project_id,
                &repository_id,
                pull_request_id,
            );
            if matches.len() > 1 {
                return Err(not_applied(PrError::new(
                    PrReason::AmbiguousRelation,
                    format!(
                        "work item #{work_item_id} already has {} matching links to pull request #{pull_request_id}",
                        matches.len()
                    ),
                )));
            }
            if matches.len() == 1 {
                let git_associated = check_git_associated(
                    client,
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    work_item_id,
                    deadline,
                )
                .await;
                return Ok(Write::unchanged(RelationState {
                    work_item_id: work_item_id as u32,
                    rev: snapshot.rev as u32,
                    explicit_relation_present: true,
                    git_associated,
                }));
            }

            let edit = port::ArtifactEdit::Add {
                url: artifact_uri,
                comment: Some(format!("Linked pull request #{pull_request_id}")),
            };
            let patched = links
                .patch(&project_id, work_item_id, snapshot.rev, &edit, deadline.clone())
                .await;
            let new_rev = match patched {
                Ok(port::PrMutation::Applied(rev)) => rev as u32,
                Ok(port::PrMutation::AppliedWithoutResult) => {
                    return Err(PrError::new(
                        PrReason::WriteResultUnavailable,
                        "Azure DevOps added the pull request relation but did not report the new WorkItem revision",
                    )
                    .with_hint(format!(
                        "Read WorkItem #{work_item_id} and list_pull_request_work_items to confirm the relation."
                    ))
                    .with_write_outcome(PrWriteOutcome::Applied));
                }
                Err(error) if error.kind() == port::PrClientErrorKind::Conflict => {
                    return Err(not_applied(PrError::new(
                        PrReason::RevisionConflict,
                        "the WorkItem revision changed before the relation could be added",
                    )));
                }
                Err(error) => {
                    let unknown = error.write_outcome() == Some(port::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    return Err(if unknown {
                        mapped.with_hint(format!(
                            "Do not repeat blindly. Read WorkItem #{work_item_id} relations before retrying."
                        ))
                    } else {
                        mapped
                    });
                }
            };

            let git_associated = check_git_associated(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                work_item_id,
                deadline,
            )
            .await;
            Ok(Write::applied(RelationState {
                work_item_id: work_item_id as u32,
                rev: new_rev,
                explicit_relation_present: true,
                git_associated,
            }))
        })
        .await
    }

    /// Remove an explicit pull request artifact relation from a same-project
    /// WorkItem using a revision-guarded JSON Patch.
    pub async fn unlink_pull_request_work_item(
        &self,
        params: UnlinkPullRequestWorkItemParams,
    ) -> Result<Write<RelationState>, PrError> {
        self.with_operation("unlink_pull_request_work_item", |deadline| async move {
            let not_applied = |error: PrError| error.with_write_outcome(PrWriteOutcome::NotApplied);
            let project_selector =
                validated_selector(&params.project, "project").map_err(not_applied)?;
            let repository_selector =
                validated_selector(&params.repository, "repository").map_err(not_applied)?;
            let pull_request_id =
                validated_pull_request_id(params.pull_request_id).map_err(not_applied)?;
            let work_item_id =
                validated_work_item_id(params.work_item_id).map_err(not_applied)?;
            if params.confirm != Some(true) {
                return Err(not_applied(PrError::new(
                    PrReason::ConfirmationRequired,
                    "unlinking a WorkItem requires confirm=true",
                )));
            }

            let client = self.client().map_err(not_applied)?;
            let links = self.links().map_err(not_applied)?;
            let (project_id, project_name, repository_id) = resolve_scope(
                client,
                &project_selector,
                &repository_selector,
                deadline.clone(),
            )
            .await
            .map_err(not_applied)?;

            let pr = client
                .get_pull_request(&project_id, &repository_id, pull_request_id, deadline.clone())
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            let _ = verified_artifact_uri(&pr, &project_id, &repository_id, pull_request_id)
                .map_err(not_applied)?;

            let snapshot = links
                .read(&project_id, work_item_id, deadline.clone())
                .await
                .map_err(PrError::from)
                .map_err(not_applied)?;
            verify_work_item_project(&snapshot, &project_id, &project_name).map_err(not_applied)?;

            let matches = matching_pr_relation_indices(
                &snapshot.relations,
                &project_id,
                &repository_id,
                pull_request_id,
            );
            if matches.len() > 1 {
                return Err(not_applied(PrError::new(
                    PrReason::AmbiguousRelation,
                    format!(
                        "work item #{work_item_id} has {} matching links to pull request #{pull_request_id}; refusing ambiguous removal",
                        matches.len()
                    ),
                )));
            }
            let Some(&index) = matches.first() else {
                let git_associated = check_git_associated(
                    client,
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    work_item_id,
                    deadline,
                )
                .await;
                return Ok(Write::unchanged(RelationState {
                    work_item_id: work_item_id as u32,
                    rev: snapshot.rev as u32,
                    explicit_relation_present: false,
                    git_associated,
                }));
            };

            let edit = port::ArtifactEdit::Remove { index };
            let patched = links
                .patch(&project_id, work_item_id, snapshot.rev, &edit, deadline.clone())
                .await;
            let new_rev = match patched {
                Ok(port::PrMutation::Applied(rev)) => rev as u32,
                Ok(port::PrMutation::AppliedWithoutResult) => {
                    return Err(PrError::new(
                        PrReason::WriteResultUnavailable,
                        "Azure DevOps removed the pull request relation but did not report the new WorkItem revision",
                    )
                    .with_hint(format!(
                        "Read WorkItem #{work_item_id} and list_pull_request_work_items to confirm the relation."
                    ))
                    .with_write_outcome(PrWriteOutcome::Applied));
                }
                Err(error) if error.kind() == port::PrClientErrorKind::Conflict => {
                    return Err(not_applied(PrError::new(
                        PrReason::RevisionConflict,
                        "the WorkItem revision changed before the relation could be removed",
                    )));
                }
                Err(error) => {
                    let unknown = error.write_outcome() == Some(port::PrWriteOutcome::Unknown);
                    let mapped = PrError::from(error);
                    return Err(if unknown {
                        mapped.with_hint(format!(
                            "Do not repeat blindly. Read WorkItem #{work_item_id} relations before retrying."
                        ))
                    } else {
                        mapped
                    });
                }
            };

            let git_associated = check_git_associated(
                client,
                &project_id,
                &repository_id,
                pull_request_id,
                work_item_id,
                deadline,
            )
            .await;
            Ok(Write::applied(RelationState {
                work_item_id: work_item_id as u32,
                rev: new_rev,
                explicit_relation_present: false,
                git_associated,
            }))
        })
        .await
    }
}

async fn resolve_scope(
    client: &std::sync::Arc<dyn port::PullRequestClient>,
    project_selector: &str,
    repository_selector: &str,
    deadline: port::PrRequestDeadline,
) -> Result<(String, String, String), PrError> {
    let project = resolve_project(client, project_selector, deadline.clone()).await?;
    let resolved = resolve_repository(client, &project, repository_selector, deadline).await?;
    Ok((
        resolved.project.id,
        resolved.project.name,
        resolved.repository.id,
    ))
}

fn scope_token(project_id: &str, repository_id: &str, pull_request_id: i64) -> String {
    format!("project:{project_id}:repository:{repository_id}:pull_request:{pull_request_id}")
}

fn work_item_ref_from_port(item: port::PullRequestWorkItemRef) -> Result<WorkItemRef, PrError> {
    let id = item
        .id
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            PrError::new(
                PrReason::UpstreamRejected,
                "associated work item carries an invalid ID",
            )
        })?;
    if item.url.trim().is_empty() {
        return Err(PrError::new(
            PrReason::UpstreamRejected,
            "associated work item carries an empty URL",
        ));
    }
    Ok(WorkItemRef { id, url: item.url })
}

fn verify_work_item_project(
    snapshot: &port::RelationSnapshot,
    project_id: &str,
    project_name: &str,
) -> Result<(), PrError> {
    let Some(team_project) = snapshot.team_project.as_deref() else {
        return Err(PrError::new(
            PrReason::ScopeUnverified,
            format!(
                "work item #{} did not report System.TeamProject; refusing unverified cross-project edit",
                snapshot.id
            ),
        ));
    };
    if !team_project.eq_ignore_ascii_case(project_name)
        && !team_project.eq_ignore_ascii_case(project_id)
    {
        return Err(PrError::new(
            PrReason::ScopeUnverified,
            format!(
                "work item #{} belongs to project {:?}, not {:?}",
                snapshot.id, team_project, project_name
            ),
        ));
    }
    Ok(())
}

fn verified_artifact_uri(
    pr: &port::PullRequest,
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
) -> Result<String, PrError> {
    let want_proj = project_id.to_ascii_lowercase();
    let want_repo = repository_id.to_ascii_lowercase();
    if let Some(server_uri) = pr.artifact_id.as_deref() {
        let Some((p, r, id)) = parse_pr_artifact_uri(server_uri) else {
            return Err(PrError::new(
                PrReason::ScopeUnverified,
                "pull request artifactId has an unexpected URI format",
            ));
        };
        if p != want_proj || r != want_repo || id != pull_request_id {
            return Err(PrError::new(
                PrReason::ScopeUnverified,
                "pull request artifactId does not match the addressed project, repository and ID",
            ));
        }
        return Ok(server_uri.to_string());
    }
    Ok(format!(
        "vstfs:///Git/PullRequestId/{project_id}%2F{repository_id}%2F{pull_request_id}"
    ))
}

fn parse_pr_artifact_uri(uri: &str) -> Option<(String, String, i64)> {
    let rest = uri.strip_prefix("vstfs:///Git/PullRequestId/")?;
    let decoded = rest.replace("%2F", "/").replace("%2f", "/");
    let mut parts = decoded.split('/');
    let proj = parts.next()?;
    let repo = parts.next()?;
    let pr_id_str = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let pr_id = pr_id_str.parse::<i64>().ok().filter(|id| *id > 0)?;
    Some((proj.to_ascii_lowercase(), repo.to_ascii_lowercase(), pr_id))
}

fn matching_pr_relation_indices(
    relations: &[port::WorkItemRelation],
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
) -> Vec<usize> {
    let want_proj = project_id.to_ascii_lowercase();
    let want_repo = repository_id.to_ascii_lowercase();
    relations
        .iter()
        .enumerate()
        .filter_map(|(idx, rel)| {
            if !rel
                .rel
                .as_deref()
                .is_some_and(|value| value.eq_ignore_ascii_case("ArtifactLink"))
            {
                return None;
            }
            if !rel
                .name
                .as_deref()
                .is_some_and(|value| value.eq_ignore_ascii_case("Pull Request"))
            {
                return None;
            }
            let (proj, repo, pr_id) = parse_pr_artifact_uri(&rel.url)?;
            (proj == want_proj && repo == want_repo && pr_id == pull_request_id).then_some(idx)
        })
        .collect()
}

async fn check_git_associated(
    client: &std::sync::Arc<dyn port::PullRequestClient>,
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
    work_item_id: i32,
    deadline: port::PrRequestDeadline,
) -> Option<bool> {
    let target = work_item_id.to_string();
    let items = client
        .list_pull_request_work_items(project_id, repository_id, pull_request_id, deadline)
        .await
        .ok()?;
    Some(items.iter().any(|item| item.id.trim() == target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_uri_accepts_encoded_and_plain_separators() {
        let p = "10000000-0000-4000-8000-000000000001";
        let r = "10000000-0000-4000-8000-000000000002";
        for uri in [
            format!("vstfs:///Git/PullRequestId/{p}/{r}/42"),
            format!("vstfs:///Git/PullRequestId/{p}%2F{r}%2F42"),
            format!("vstfs:///Git/PullRequestId/{p}%2f{r}%2f42"),
        ] {
            assert_eq!(
                parse_pr_artifact_uri(&uri),
                Some((p.to_string(), r.to_string(), 42))
            );
        }
        assert_eq!(parse_pr_artifact_uri("vstfs:///Git/Commit/abc"), None);
        assert_eq!(
            parse_pr_artifact_uri(&format!("vstfs:///Git/PullRequestId/{p}/{r}/42/extra")),
            None
        );
    }
}
