//! Revision use cases: commits, iterations, iteration changes and
//! `find_change` for revision-aware review.

use azure_devops_client::pull_request as port;

use super::{PrScope, PullRequestOperations, paginate, resolve_project, resolve_repository};

use crate::domain::pull_request::{
    Change, Commit, CommitIdentity, CursorBinding, Iteration, ListPullRequestChangesParams,
    ListPullRequestCommitsParams, ListPullRequestIterationsParams, Page, PrError, PrReason,
    decode_cursor, observed_commit_id, page_limit, validated_compare_to, validated_iteration,
    validated_pull_request_id, validated_selector, validated_tracking_id,
};

impl PullRequestOperations {
    /// List commits that belong to a pull request.
    pub async fn list_pull_request_commits(
        &self,
        params: ListPullRequestCommitsParams,
    ) -> Result<Page<Commit>, PrError> {
        self.with_operation("list_pull_request_commits", |deadline| async move {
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
                operation: "list_pull_request_commits",
                api_version: client.api_version().as_str(),
                scope: &scope,
                filter: None,
            };
            let offset = decode_offset(params.cursor.as_deref(), &binding)?;
            let raw = client
                .list_pull_request_commits(&project_id, &repository_id, pull_request_id, deadline)
                .await
                .map_err(PrError::from)?;
            let commits = raw
                .into_iter()
                .map(commit_from_port)
                .collect::<Result<Vec<_>, _>>()?;
            paginate(commits, offset, limit, &binding)
        })
        .await
    }

    /// List iterations that belong to a pull request.
    pub async fn list_pull_request_iterations(
        &self,
        params: ListPullRequestIterationsParams,
    ) -> Result<Page<Iteration>, PrError> {
        self.with_operation("list_pull_request_iterations", |deadline| async move {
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
                operation: "list_pull_request_iterations",
                api_version: client.api_version().as_str(),
                scope: &scope,
                filter: None,
            };
            let offset = decode_offset(params.cursor.as_deref(), &binding)?;
            let raw = match client
                .list_pull_request_iterations(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    deadline.clone(),
                )
                .await
            {
                Ok(raw) if raw.is_empty() => {
                    ensure_iterations_supported(
                        client,
                        &project_id,
                        &repository_id,
                        pull_request_id,
                        deadline,
                    )
                    .await?;
                    raw
                }
                Ok(raw) => raw,
                Err(error) if error.kind() == port::PrClientErrorKind::NotFound => {
                    ensure_iterations_supported(
                        client,
                        &project_id,
                        &repository_id,
                        pull_request_id,
                        deadline,
                    )
                    .await?;
                    return Err(PrError::from(error));
                }
                Err(error) => return Err(PrError::from(error)),
            };
            let iterations = raw
                .into_iter()
                .map(iterations_from_port)
                .collect::<Result<Vec<_>, _>>()?;
            paginate(iterations, offset, limit, &binding)
        })
        .await
    }

    /// List the changes of one iteration comparison.
    pub async fn list_pull_request_changes(
        &self,
        params: ListPullRequestChangesParams,
    ) -> Result<Page<Change>, PrError> {
        self.with_operation("list_pull_request_changes", |deadline| async move {
            let limit = page_limit(params.limit)?;
            let project_selector = validated_selector(&params.project, "project")?;
            let repository_selector = validated_selector(&params.repository, "repository")?;
            let pull_request_id = validated_pull_request_id(params.pull_request_id)?;
            let iteration = validated_iteration(params.iteration)?;
            let compare_to = validated_compare_to(params.compare_to.unwrap_or(0), iteration)?;

            let client = self.client()?;
            let (project_id, repository_id) = resolve_scope(
                client,
                &project_selector,
                &repository_selector,
                deadline.clone(),
            )
            .await?;
            let scope = scope_token(&project_id, &repository_id, pull_request_id);
            let filter = format!("iteration={iteration};compare_to={compare_to}");
            let binding = CursorBinding {
                operation: "list_pull_request_changes",
                api_version: client.api_version().as_str(),
                scope: &scope,
                filter: Some(&filter),
            };
            let offset = decode_offset(params.cursor.as_deref(), &binding)?;
            let raw = match client
                .list_pull_request_changes(
                    &project_id,
                    &repository_id,
                    pull_request_id,
                    iteration,
                    compare_to,
                    deadline.clone(),
                )
                .await
            {
                Ok(raw) => raw,
                Err(error) if error.kind() == port::PrClientErrorKind::NotFound => {
                    ensure_iterations_supported(
                        client,
                        &project_id,
                        &repository_id,
                        pull_request_id,
                        deadline,
                    )
                    .await?;
                    return Err(PrError::from(error));
                }
                Err(error) => return Err(PrError::from(error)),
            };
            let changes = raw
                .into_iter()
                .map(change_from_port)
                .collect::<Result<Vec<_>, _>>()?;
            paginate(changes, offset, limit, &binding)
        })
        .await
    }

    /// Resolve one change by tracking ID within a resolved pull request scope.
    ///
    /// Follows the change pages through the client and fails with `not_found`
    /// when the ID is absent from the comparison.
    pub async fn find_change(
        &self,
        scope: &PrScope,
        iteration: u32,
        compare_to: u32,
        tracking_id: u32,
    ) -> Result<Change, PrError> {
        self.with_operation("find_change", |deadline| async move {
            let client = self.client()?;
            find_change_with_deadline(client, scope, iteration, compare_to, tracking_id, deadline)
                .await
        })
        .await
    }
}

pub(super) async fn find_raw_change_with_deadline(
    client: &std::sync::Arc<dyn port::PullRequestClient>,
    scope: &PrScope,
    iteration: u32,
    compare_to: u32,
    tracking_id: u32,
    deadline: port::PrRequestDeadline,
) -> Result<port::PullRequestChange, PrError> {
    let iteration = validated_iteration(iteration)?;
    let compare_to = validated_compare_to(compare_to, iteration)?;
    let tracking_id = validated_tracking_id(tracking_id)?;
    let raw = match client
        .list_pull_request_changes(
            &scope.project_id,
            &scope.repository_id,
            scope.pull_request_id,
            iteration,
            compare_to,
            deadline.clone(),
        )
        .await
    {
        Ok(raw) => raw,
        Err(error) if error.kind() == port::PrClientErrorKind::NotFound => {
            ensure_iterations_supported(
                client,
                &scope.project_id,
                &scope.repository_id,
                scope.pull_request_id,
                deadline,
            )
            .await?;
            return Err(PrError::from(error));
        }
        Err(error) => return Err(PrError::from(error)),
    };
    for entry in raw {
        if entry.change_tracking_id == tracking_id as i64 {
            return Ok(entry);
        }
    }
    Err(PrError::new(
        PrReason::NotFound,
        format!("change tracking id {tracking_id} is not in iteration {iteration}"),
    ))
}

pub(super) async fn find_change_with_deadline(
    client: &std::sync::Arc<dyn port::PullRequestClient>,
    scope: &PrScope,
    iteration: u32,
    compare_to: u32,
    tracking_id: u32,
    deadline: port::PrRequestDeadline,
) -> Result<Change, PrError> {
    let entry =
        find_raw_change_with_deadline(client, scope, iteration, compare_to, tracking_id, deadline)
            .await?;
    change_from_port(entry)
}

async fn resolve_scope(
    client: &std::sync::Arc<dyn azure_devops_client::pull_request::PullRequestClient>,
    project_selector: &str,
    repository_selector: &str,
    deadline: azure_devops_client::pull_request::PrRequestDeadline,
) -> Result<(String, String), PrError> {
    let project = resolve_project(client, project_selector, deadline.clone()).await?;
    let resolved = resolve_repository(client, &project, repository_selector, deadline).await?;
    Ok((resolved.project.id, resolved.repository.id))
}

pub(super) async fn ensure_iterations_supported(
    client: &std::sync::Arc<dyn port::PullRequestClient>,
    project_id: &str,
    repository_id: &str,
    pull_request_id: i64,
    deadline: port::PrRequestDeadline,
) -> Result<(), PrError> {
    if let Ok(pull_request) = client
        .get_pull_request(project_id, repository_id, pull_request_id, deadline)
        .await
        && pull_request.supports_iterations == Some(false)
    {
        return Err(PrError::new(
            PrReason::UnsupportedOperation,
            "this pull request does not support iterations",
        ));
    }
    Ok(())
}

fn scope_token(project_id: &str, repository_id: &str, pull_request_id: i64) -> String {
    format!("project:{project_id}:repository:{repository_id}:pull_request:{pull_request_id}")
}

fn decode_offset(cursor: Option<&str>, binding: &CursorBinding<'_>) -> Result<usize, PrError> {
    cursor
        .map(|cursor| decode_cursor(cursor, binding))
        .transpose()
        .map(Option::unwrap_or_default)
}

fn commit_from_port(commit: port::PullRequestCommit) -> Result<Commit, PrError> {
    let subject = commit
        .comment
        .as_deref()
        .and_then(|comment| comment.lines().next())
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string);
    Ok(Commit {
        commit_id: observed_commit_id(&commit.commit_id, "commit_id")?,
        author: commit.author.map(commit_identity),
        committer: commit.committer.map(commit_identity),
        comment: commit.comment.filter(|value| !value.trim().is_empty()),
        subject,
        url: commit.url,
    })
}

fn commit_identity(identity: port::PullRequestCommitIdentity) -> CommitIdentity {
    CommitIdentity {
        name: identity.name.filter(|value| !value.trim().is_empty()),
        email: identity.email.filter(|value| !value.trim().is_empty()),
        date: identity.date.filter(|value| !value.trim().is_empty()),
    }
}

fn iterations_from_port(iteration: port::PullRequestIteration) -> Result<Iteration, PrError> {
    let commit = |value: Option<String>, field: &str| -> Result<Option<String>, PrError> {
        value
            .as_deref()
            .map(|id| observed_commit_id(id, field))
            .transpose()
    };
    Ok(Iteration {
        id: observed_positive_u32(iteration.id, "iteration_id")?,
        source_commit_id: commit(iteration.source_commit_id, "source commit ID")?,
        target_commit_id: commit(iteration.target_commit_id, "target commit ID")?,
        common_commit_id: commit(iteration.common_commit_id, "common commit ID")?,
        created_date: iteration.created_date,
        updated_date: iteration.updated_date,
        reason: iteration.reason,
    })
}

pub(super) fn change_from_port(change: port::PullRequestChange) -> Result<Change, PrError> {
    let object = |value: Option<String>, field: &str| -> Result<Option<String>, PrError> {
        value
            .as_deref()
            .map(|id| observed_commit_id(id, field))
            .transpose()
    };
    let change_tracking_id = if change.is_folder {
        u32::try_from(change.change_tracking_id).map_err(|_| {
            PrError::new(
                PrReason::UpstreamRejected,
                "change_tracking_id is outside the supported range",
            )
        })?
    } else {
        observed_positive_u32(change.change_tracking_id, "change_tracking_id")?
    };
    Ok(Change {
        change_tracking_id,
        change_type: change.change_type.filter(|value| !value.trim().is_empty()),
        old_path: change.old_path.filter(|value| !value.trim().is_empty()),
        new_path: change.new_path.filter(|value| !value.trim().is_empty()),
        old_object_id: object(change.old_object_id, "old object ID")?,
        new_object_id: object(change.new_object_id, "new object ID")?,
        is_folder: change.is_folder,
    })
}

fn observed_positive_u32(value: i64, field: &str) -> Result<u32, PrError> {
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
