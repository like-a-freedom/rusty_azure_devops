# 0019. Azure Repos pull request boundary

**Status:** accepted

## Context

The existing SDK adapter enables WIT and Core. Its fallback negotiates versions.
PR review spans Git, Policy and WIT. A posted reply can survive a lost response,
and an accepted completion can still fail asynchronously. A WorkItem Comment
has no iteration, code range or review thread lifecycle.

## Decision

Follow [ADR-0018](0018-dashboard-rest-client-boundary.md). Put a typed
`PullRequestClient` port and `AzurePullRequestClient` REST adapter under
`crates/azure_devops_client/src/pull_request/`. Group methods by repository,
lifecycle, review, threads, changes and checks. Keep endpoint DTOs private.
Use a narrow `PullRequestLinks` port for revision-guarded WIT artifact patches.
Implement it with the same bounded transport. Keep the existing WorkItem
Relation and Comment contracts intact.

Compose these in `rusty_azure_devops/src/bootstrap.rs` with existing endpoint,
PAT, CA and version settings. Inject shared `PullRequestOperations` into both
binaries. A profile failure disables only affected operations. Split application
code under `src/operations/pull_request/` by the same use cases. Domain values
validate scope, refs, object IDs, votes, anchors and transitions. Operations
coordinate reads, guards and reconciliation. The adapter handles URLs, version
selection, serialization, limits and transport outcomes. CLI and MCP translate
inputs and render the same results. No persistent review state.

## Alternatives and consequences

- Enabling SDK Git reduces DTO code. It still needs explicit verification of
  request field omission, endpoint versions and write replay. Avoid spreading
  SDK exceptions through existing WorkItem fallback code.
- Raw REST passthrough minimizes implementation but cannot enforce field
  allowlists, typed outcomes or agent-facing contracts. Exclude it.
- Dedicated REST adds contract fixtures and maintenance. Reuse neutral HTTP
  mechanics only after characterizing dashboard behavior. Keep versions,
  routes and reasons local. Never replay a mutation through SDK fallback.

[ADR-0009](0009-tool-surface-contract.md) applies to each shipped slice.
The [feature specification](../pull-requests-design.md)
defines the public contract and compatibility gates.
