//! Search and inspection use cases: `list_pull_requests` and
//! `get_pull_request`.

use azure_devops_client::pull_request as port;
use azure_devops_client::pull_request::{PullRequestSearch, PullRequestSearchStatus};

use super::{PullRequestOperations, paginate_window, resolve_project, resolve_repository};

use crate::domain::pull_request::{
    CursorBinding, GetPullRequestParams, ListPullRequestsParams, Page, PrError, PrReason,
    PullRequest, PullRequestCompletionOptions, PullRequestIdentity, PullRequestReviewer,
    PullRequestStatusFilter, PullRequestSummary, RepositoryReference, canonical_guid,
    decode_cursor, description_preview, normalized_branch_ref, observed_commit_id, observed_guid,
    page_limit, validated_pull_request_id, validated_selector,
};

impl PullRequestOperations {
    /// Search pull requests in a project or one repository.
    ///
    /// The search defaults to active pull requests. The cursor is bound to the
    /// scope and every filter, so it cannot be replayed against another search.
    pub async fn list_pull_requests(
        &self,
        params: ListPullRequestsParams,
    ) -> Result<Page<PullRequestSummary>, PrError> {
        self.with_operation("list_pull_requests", |deadline| async move {
            let limit = page_limit(params.limit)?;
            let project_selector = validated_selector(&params.project, "project")?;
            let repository_selector = params
                .repository
                .as_deref()
                .map(|value| validated_selector(value, "repository"))
                .transpose()?;
            let status = params.status.unwrap_or_default();
            let creator_id = params
                .creator_id
                .as_deref()
                .map(|value| canonical_guid(value, "creator_id"))
                .transpose()?;
            let reviewer_id = params
                .reviewer_id
                .as_deref()
                .map(|value| canonical_guid(value, "reviewer_id"))
                .transpose()?;
            let source = params
                .source
                .as_deref()
                .map(|value| normalized_branch_ref(value, "source"))
                .transpose()?;
            let target = params
                .target
                .as_deref()
                .map(|value| normalized_branch_ref(value, "target"))
                .transpose()?;

            let client = self.client()?;
            let project = resolve_project(client, &project_selector, deadline.clone()).await?;
            let repository = match &repository_selector {
                Some(selector) => Some(
                    resolve_repository(client, &project, selector, deadline.clone())
                        .await?
                        .repository,
                ),
                None => None,
            };

            let scope = match &repository {
                Some(repository) => format!("project:{}:repository:{}", project.id, repository.id),
                None => format!("project:{}", project.id),
            };
            let filter = format!(
                "status={};creator={};reviewer={};source={};target={}",
                status_token(status),
                creator_id.as_deref().unwrap_or(""),
                reviewer_id.as_deref().unwrap_or(""),
                source.as_deref().unwrap_or(""),
                target.as_deref().unwrap_or(""),
            );
            let binding = CursorBinding {
                operation: "list_pull_requests",
                api_version: client.api_version().as_str(),
                scope: &scope,
                filter: Some(&filter),
            };
            let offset = match params.cursor.as_deref() {
                Some(raw) => decode_cursor(raw, &binding)?,
                None => 0,
            };
            let skip = u32::try_from(offset)
                .map_err(|_| PrError::invalid_input("cursor", "carries an unsupported offset"))?;
            let top = u32::try_from(limit + 1)
                .map_err(|_| PrError::invalid_input("limit", "is too large"))?;

            // One extra item reveals whether another page exists.
            let upstream = client
                .list_pull_requests(
                    &project.id,
                    &PullRequestSearch {
                        repository_id: repository.as_ref().map(|repository| repository.id.clone()),
                        status: search_status(status),
                        creator_id,
                        reviewer_id,
                        source_ref_name: source,
                        target_ref_name: target,
                        skip,
                        top,
                    },
                    deadline,
                )
                .await
                .map_err(PrError::from)?;

            let mut summaries = Vec::with_capacity(upstream.len());
            for pull_request in upstream {
                summaries.push(summarize(pull_request, &project.id, repository.as_ref())?);
            }
            paginate_window(summaries, offset, limit, &binding)
        })
        .await
    }

    /// Read one pull request with its full description and review state.
    pub async fn get_pull_request(
        &self,
        params: GetPullRequestParams,
    ) -> Result<PullRequest, PrError> {
        self.with_operation("get_pull_request", |deadline| async move {
            let project_selector = validated_selector(&params.project, "project")?;
            let repository_selector = validated_selector(&params.repository, "repository")?;
            let pull_request_id = validated_pull_request_id(params.pull_request_id)?;
            let client = self.client()?;
            let project = resolve_project(client, &project_selector, deadline.clone()).await?;
            let resolved =
                resolve_repository(client, &project, &repository_selector, deadline.clone())
                    .await?;
            let upstream = client
                .get_pull_request(
                    &resolved.project.id,
                    &resolved.repository.id,
                    pull_request_id,
                    deadline,
                )
                .await
                .map_err(PrError::from)?;
            detail(upstream, &resolved.project.id, &resolved.repository.id)
        })
        .await
    }
}

fn status_token(status: PullRequestStatusFilter) -> &'static str {
    match status {
        PullRequestStatusFilter::Active => "active",
        PullRequestStatusFilter::Abandoned => "abandoned",
        PullRequestStatusFilter::Completed => "completed",
        PullRequestStatusFilter::All => "all",
    }
}

fn search_status(status: PullRequestStatusFilter) -> PullRequestSearchStatus {
    match status {
        PullRequestStatusFilter::Active => PullRequestSearchStatus::Active,
        PullRequestStatusFilter::Abandoned => PullRequestSearchStatus::Abandoned,
        PullRequestStatusFilter::Completed => PullRequestSearchStatus::Completed,
        PullRequestStatusFilter::All => PullRequestSearchStatus::All,
    }
}

fn pull_request_number(id: i64) -> Result<u32, PrError> {
    u32::try_from(id)
        .ok()
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            PrError::new(
                PrReason::UpstreamRejected,
                "Azure DevOps reported an invalid pull request ID",
            )
        })
}

fn repository_reference(
    pull_request: &port::PullRequest,
    expected_repository: Option<&str>,
) -> Result<RepositoryReference, PrError> {
    let reported = pull_request.repository_id.as_deref().ok_or_else(|| {
        PrError::new(
            PrReason::ScopeUnverified,
            "Azure DevOps did not report the repository of the pull request",
        )
    })?;
    let id = observed_guid(reported, "repository_id")?;
    if let Some(expected) = expected_repository
        && !id.eq_ignore_ascii_case(expected)
    {
        return Err(PrError::new(
            PrReason::ScopeUnverified,
            "the pull request belongs to another repository",
        ));
    }
    Ok(RepositoryReference {
        id,
        name: pull_request.repository_name.clone(),
    })
}

fn verify_project(pull_request: &port::PullRequest, project_id: &str) -> Result<(), PrError> {
    if let Some(reported) = pull_request.project_id.as_deref() {
        let reported = observed_guid(reported, "project_id")?;
        if !reported.eq_ignore_ascii_case(project_id) {
            return Err(PrError::new(
                PrReason::ScopeUnverified,
                "the pull request belongs to another project",
            ));
        }
    }
    Ok(())
}

fn identity(
    value: Option<port::PullRequestIdentity>,
) -> Result<Option<PullRequestIdentity>, PrError> {
    value
        .map(|identity| {
            Ok(PullRequestIdentity {
                id: observed_guid(&identity.id, "identity id")?,
                display_name: identity.display_name,
                unique_name: identity.unique_name,
            })
        })
        .transpose()
}

fn web_url(pull_request: &port::PullRequest, id: u32) -> Option<String> {
    pull_request
        .repository_web_url
        .as_deref()
        .map(|base| format!("{}/pullrequest/{id}", base.trim_end_matches('/')))
}

fn summarize(
    pull_request: port::PullRequest,
    project_id: &str,
    scope_repository: Option<&crate::domain::pull_request::Repository>,
) -> Result<PullRequestSummary, PrError> {
    verify_project(&pull_request, project_id)?;
    let repository = repository_reference(
        &pull_request,
        scope_repository.map(|repository| repository.id.as_str()),
    )?;
    let id = pull_request_number(pull_request.id)?;
    let (description_preview, description_truncated) = match pull_request.description.as_deref() {
        Some(text) if !text.is_empty() => {
            let (preview, truncated) = description_preview(text);
            (Some(preview), Some(truncated))
        }
        _ => (None, None),
    };
    Ok(PullRequestSummary {
        pull_request_id: id,
        repository,
        title: pull_request.title.clone(),
        status: pull_request.status.clone(),
        is_draft: pull_request.is_draft,
        created_by: identity(pull_request.created_by.clone())?,
        creation_date: pull_request.creation_date.clone(),
        source_ref_name: pull_request.source_ref_name.clone(),
        target_ref_name: pull_request.target_ref_name.clone(),
        description_preview,
        description_truncated,
        web_url: web_url(&pull_request, id),
    })
}

pub(super) fn detail(
    pull_request: port::PullRequest,
    project_id: &str,
    repository_id: &str,
) -> Result<PullRequest, PrError> {
    verify_project(&pull_request, project_id)?;
    let repository = repository_reference(&pull_request, Some(repository_id))?;
    let id = pull_request_number(pull_request.id)?;
    let commit = |value: &Option<String>, field: &str| -> Result<Option<String>, PrError> {
        value
            .as_deref()
            .map(|commit| observed_commit_id(commit, field))
            .transpose()
    };
    let mut reviewers = Vec::with_capacity(pull_request.reviewers.len());
    for reviewer in &pull_request.reviewers {
        reviewers.push(PullRequestReviewer {
            identity: identity(Some(reviewer.identity.clone()))?
                .ok_or_else(|| PrError::new(PrReason::UpstreamRejected, "a reviewer has no ID"))?,
            vote: reviewer.vote,
            is_required: reviewer.is_required,
            is_container: reviewer.is_container,
            has_declined: reviewer.has_declined,
        });
    }
    let web_url = web_url(&pull_request, id);
    Ok(PullRequest {
        pull_request_id: id,
        repository,
        project_id: pull_request
            .project_id
            .as_deref()
            .map(|value| observed_guid(value, "project_id"))
            .transpose()?,
        title: pull_request.title.clone(),
        description: pull_request.description.clone(),
        status: pull_request.status.clone(),
        is_draft: pull_request.is_draft,
        source_ref_name: pull_request.source_ref_name.clone(),
        target_ref_name: pull_request.target_ref_name.clone(),
        source_commit_id: commit(&pull_request.last_merge_source_commit, "source commit ID")?,
        target_commit_id: commit(&pull_request.last_merge_target_commit, "target commit ID")?,
        merge_status: pull_request.merge_status.clone(),
        created_by: identity(pull_request.created_by.clone())?,
        creation_date: pull_request.creation_date.clone(),
        closed_date: pull_request.closed_date.clone(),
        closed_by: identity(pull_request.closed_by.clone())?,
        merge_commit_id: commit(&pull_request.last_merge_commit, "merge commit ID")?,
        reviewers,
        auto_complete_set_by: identity(pull_request.auto_complete_set_by.clone())?,
        completion_options: pull_request.completion_options.as_ref().map(|options| {
            PullRequestCompletionOptions {
                merge_strategy: options.merge_strategy.clone(),
                delete_source_branch: options.delete_source_branch,
                transition_work_items: options.transition_work_items,
                bypass_policy: options.bypass_policy,
            }
        }),
        fork_source_repository_id: pull_request
            .fork_source_repository_id
            .as_deref()
            .map(|value| observed_guid(value, "fork source repository id"))
            .transpose()?,
        web_url,
    })
}
