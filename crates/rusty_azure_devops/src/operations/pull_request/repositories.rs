//! Discovery use cases: repositories in a project and branches in a
//! repository.

use super::{PullRequestOperations, paginate, resolve_project, resolve_repository};

use crate::domain::pull_request::{
    Branch, CursorBinding, ListBranchesParams, ListRepositoriesParams, Page, PrError, PrReason,
    Repository, decode_cursor, observed_branch_ref, observed_guid, observed_object_id, page_limit,
    validated_prefix, validated_selector,
};

impl PullRequestOperations {
    /// List repositories in a project, one bounded page at a time.
    pub async fn list_repositories(
        &self,
        params: ListRepositoriesParams,
    ) -> Result<Page<Repository>, PrError> {
        self.with_operation("list_repositories", |deadline| async move {
            let limit = page_limit(params.limit)?;
            let selector = validated_selector(&params.project, "project")?;
            let client = self.client()?;
            let project = resolve_project(client, &selector, deadline.clone()).await?;
            let scope = format!("project:{}", project.id);
            let binding = CursorBinding {
                operation: "list_repositories",
                api_version: client.api_version().as_str(),
                scope: &scope,
                filter: None,
            };
            let offset = match params.cursor.as_deref() {
                Some(raw) => decode_cursor(raw, &binding)?,
                None => 0,
            };
            let upstream = client
                .list_repositories(&project.id, deadline)
                .await
                .map_err(PrError::from)?;
            let mut repositories = Vec::with_capacity(upstream.len());
            for repository in upstream {
                if !repository.project_id.eq_ignore_ascii_case(&project.id) {
                    return Err(PrError::new(
                        PrReason::UpstreamRejected,
                        "Azure DevOps reported a repository in another project",
                    ));
                }
                if repository.name.trim().is_empty()
                    || repository.name.chars().any(char::is_control)
                {
                    return Err(PrError::new(
                        PrReason::UpstreamRejected,
                        "Azure DevOps reported a repository without a usable name",
                    ));
                }
                repositories.push(Repository {
                    id: observed_guid(&repository.id, "repository_id")?,
                    name: repository.name,
                    default_branch: repository
                        .default_branch
                        .filter(|branch| !branch.trim().is_empty()),
                    web_url: repository.web_url.filter(|url| !url.trim().is_empty()),
                });
            }
            paginate(repositories, offset, limit, &binding)
        })
        .await
    }

    /// List branch heads under `refs/heads/` in a repository.
    pub async fn list_branches(&self, params: ListBranchesParams) -> Result<Page<Branch>, PrError> {
        self.with_operation("list_branches", |deadline| async move {
            let limit = page_limit(params.limit)?;
            let selector = validated_selector(&params.project, "project")?;
            let repository_selector = validated_selector(&params.repository, "repository")?;
            let prefix = validated_prefix(params.prefix.as_deref())?;
            let client = self.client()?;
            let project = resolve_project(client, &selector, deadline.clone()).await?;
            let resolved =
                resolve_repository(client, &project, &repository_selector, deadline.clone())
                    .await?;
            let scope = format!(
                "project:{}:repository:{}",
                resolved.project.id, resolved.repository.id
            );
            let binding = CursorBinding {
                operation: "list_branches",
                api_version: client.api_version().as_str(),
                scope: &scope,
                filter: prefix.as_deref(),
            };
            let offset = match params.cursor.as_deref() {
                Some(raw) => decode_cursor(raw, &binding)?,
                None => 0,
            };
            let upstream = client
                .list_refs(
                    &resolved.project.id,
                    &resolved.repository.id,
                    prefix.as_deref(),
                    deadline,
                )
                .await
                .map_err(PrError::from)?;
            let expected = format!("refs/heads/{}", prefix.as_deref().unwrap_or(""));
            let mut branches = Vec::with_capacity(upstream.len());
            for branch in upstream {
                if !branch.ref_name.starts_with("refs/heads/")
                    || !branch.ref_name.starts_with(&expected)
                {
                    continue;
                }
                branches.push(Branch {
                    ref_name: observed_branch_ref(&branch.ref_name)?,
                    object_id: observed_object_id(&branch.object_id)?,
                });
            }
            paginate(branches, offset, limit, &binding)
        })
        .await
    }
}
