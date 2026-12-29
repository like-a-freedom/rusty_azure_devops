# Azure Repos pull requests

**Implemented · 2026-12-16 · CLI and MCP · Server and Services**

## Intent and approaches

An author can open and maintain a PR from a pushed branch. A reviewer can
inspect a specific revision, discuss code, vote and verify the outcome.
An integrator can see blockers and explicitly request completion. A caller
can recover after an interrupted write without posting a second comment.

The user selected full coverage delivered in independently usable increments.
A lifecycle-only release as the final scope would leave review in the browser.
One full release would couple basic authoring to the least portable endpoints.
The numbered capabilities below define cumulative acceptance boundaries.
Architecture and interface defaults are design proposals under
[ADR-0019](adr/0019-pull-request-boundary.md).

Scope is Azure Repos Git within one repository and project. Exclude local Git,
push, fork creation, cross-repository PR creation, conflict resolution, branching
writes, policy changes or bypass, arbitrary REST and permanent PR deletion.
Read fork metadata when returned. Refuse operations requiring an unverified
source repository. Never delete a source branch or transition WorkItems as a
side effect. Publishing draft changes visibility to reviewers, it does not push code.

## Public contract

Each row names one MCP Tool. Replace underscores with hyphens for the flat
`ado-cli` command and use kebab-case long flags for snake_case inputs.
P = required project name or GUID, R = P + repository name or GUID,
Q = R + positive pull_request_id, T = Q + positive thread_id.
Resolve names within the configured collection to canonical GUIDs before
writes. Reject scope mismatches. Never infer a remote from the working tree.
Question marks denote optional inputs. IDs for identities are GUIDs.
Use full SHA-1 object IDs, normalize short branch names to refs/heads/...,
reject foreign namespaces, invalid Git refs and equal source and target.
Accept literal Markdown strings, preserve newlines and never interpret HTML
as WorkItem rich text. Reject unknown keys, nulls and blank required text.

### PR-1. Discovery and authoring

| Tool | Inputs | Result |
|---|---|---|
| list_repositories | P | id, name, default branch, web URL |
| list_branches | R, prefix? | full ref and object ID |
| list_pull_requests | P, repository?, status?, creator_id?, reviewer_id?, source?, target? | summaries with repository and PR IDs |
| get_pull_request | Q | full PR |
| create_pull_request | R, source, target, title, description?, draft? | created PR |
| update_pull_request | Q, title?, description?, target? | updated PR |
| abandon_pull_request | Q, confirm | PR |
| reactivate_pull_request | Q | PR |

Search defaults to active, also supports abandoned, completed, all.
Summary includes title, creator, status, draft, refs, creation time and web URL.
Treat list descriptions as previews (400 characters). Detail adds full description,
repository/project IDs, source and target commit IDs when available, merge status,
reviewers, auto-complete identity and completion metadata. Preserve absent values.
Create defaults to published. Require existing branches. A duplicate active pair
is a conflict, return the existing ID if known. No automatic update on duplicate.
PATCH only explicitly supplied fields, require at least one, allow empty description
to clear, cap description at 4000 characters. Retarget only when supported.
Source is immutable. Active → abandoned → active preserves ID and history.
Completed is terminal. No delete alias. New pushed commits create server-side
updates independently of editing metadata.

### PR-2. Discussion

| Tool | Inputs | Result |
|---|---|---|
| list_pull_request_threads | Q, status?, include_deleted? | threads with comments |
| get_pull_request_thread | T | thread, context and comments |
| create_pull_request_thread | Q, content, anchor? | thread with root comment |
| reply_pull_request_comment | T, parent_comment_id, content | new comment |
| update_pull_request_comment | T, comment_id, content | edited comment |
| delete_pull_request_comment | T, comment_id, confirm | IDs and deletion acknowledgement |
| update_pull_request_thread | T, status | updated thread |

Start with general threads. Add anchor input in PR-3. Return IDs, authors,
timestamps, parent IDs, type, content, deletion flags and available tracking
context. Hide deleted content, retain tombstones needed to connect replies.
Default include_deleted=false omits fully deleted threads. Preserve system events
as read-only. Validate parent membership and send its actual ID. Only edit or
delete the authenticated author's live text comments. Reject writes to deleted
threads. Deletion can leave a tombstone or remove the last visible comment.
Thread status accepts active (reopen), fixed (resolve), wontFix, closed,
byDesign and pending. Preserve unknown upstream states for reads. Never
resolve on reply or vote. Allow discussion writes on active PRs only.

### PR-3. Revision-aware review

| Tool | Inputs | Result |
|---|---|---|
| list_pull_request_commits | Q | commit IDs, author, date and subject |
| list_pull_request_iterations | Q | iteration IDs and source, target, common commits |
| list_pull_request_changes | Q, iteration, compare_to? | change type, old/new path, tracking ID, object IDs |
| get_pull_request_diff | Q, iteration, compare_to?, change_tracking_id | paths, commit pair, unified diff or omission reason |

Use a positive iteration and an earlier compare_to (0 by default, common commit).
Resolve both immutable commits from the iteration records. Follow change pages
until the tracking ID is found or exhaustion. Fetch Git Items at exact commit
versions for the old and new paths, using an empty side for add/delete.
Generate a deterministic UTF-8 unified diff with three context lines locally.
Keep final newline markers. Cap each side at 512 KiB and generated output at
1 MiB. Bound CPU work, return metadata and omission reason for binary,
non-UTF-8, LFS, submodule, excessive size or work budget. Never report these
as unchanged. No checkout or execution. Diff algorithm is a builder choice
subject to repository dependency rules.

Inline anchor = {iteration, compare_to, change_tracking_id, path, side,
start_line, start_offset, end_line, end_offset}. CLI flattens with --anchor-*
flags. Require all or none, one-based ordered positions, left for old or right
for new. Verify path and side against the change, reject stale latest iteration
or unavailable side. Map positions to threadContext.filePath and left/right
FileStart/FileEnd, tracking ID to pullRequestThreadContext.changeTrackingId
and comparison to iterationContext.firstComparingIteration/secondComparingIteration
(use iteration/iteration for common-base mode). Never silently post a general
comment. Re-read moved thread context after pushes.

### PR-4. Reviewers and WorkItems

| Tool | Inputs | Result |
|---|---|---|
| list_pull_request_reviewers | Q | identity, required flag, vote and group attribution |
| add_pull_request_reviewer | Q, reviewer_id, required? | reviewer |
| remove_pull_request_reviewer | Q, reviewer_id, confirm | acknowledgement |
| vote_pull_request | Q, vote, expected_source_commit | caller's recorded vote |
| list_pull_request_work_items | Q | associated WorkItem IDs and URLs |
| link_pull_request_work_item | Q, work_item_id | WorkItem ID and revision |
| unlink_pull_request_work_item | Q, work_item_id, confirm | WorkItem ID and revision |

Resolve the authenticated identity through configured collection connectionData
(authenticatedUser.id), never from display name or caller-supplied voter.
Fail closed if unavailable. Accept explicit reviewer GUIDs from Azure DevOps.
Before adding, removing or voting, verify the same active pull request,
project and repository required for discussion writes.
Add defaults to optional with vote 0. Do not overwrite an existing reviewer's
vote. Reject an incompatible existing assignment. Respect policy-required
reviewers. Vote approve=10, approve_with_suggestions=5, reset=0, wait=-5,
reject=-10. Never vote on behalf of a group. A push can race the preflight
check. Report a changed head after voting without casting another vote.

List via Git workitems. For writes read the same-project WorkItem with Relations
and revision. Match ArtifactLink named Pull Request against the canonical
PR artifact ID (prefer verified server artifactId, compare encoded separators
consistently). Patch WIT with application/json-patch+json, test /rev first,
then add /relations/- or remove the single matching /relations/{index}.
Duplicate link and already absent explicit relation are unchanged outcomes.
Reject multiple matches. Never remove a WorkItem-to-WorkItem Relation.
Commit-derived associations may remain after unlink. Report explicit relation
state separately from Git associations.

### PR-5. Checks and completion

| Tool | Inputs | Result |
|---|---|---|
| set_pull_request_draft | Q, draft | PR (false publishes) |
| get_pull_request_checks | Q | merge status, policy evaluations, statuses and blockers |
| set_pull_request_auto_complete | Q, enabled, strategy?, expected_source_commit?, confirm | PR and effective setting |
| complete_pull_request | Q, strategy, expected_source_commit, merge_message?, confirm | PR ID, requested head, completion state and merge commit if known |

Read current PR, PR statuses and Policy evaluations independently. Include
context, state, iteration if known, blocking/enabled flags, details URL and
per-source errors. Exclude stale iteration statuses from current evidence.
Report conflicts via mergeStatus, never promise file-level conflict data.
Classify as blocked for known blocking failures, draft, conflicts or inactive,
pending for running required checks, unknown for missing evidence or a changed
head, otherwise no_known_blockers. Known blockers take precedence over gaps,
then unknown, then pending. Optional failures remain visible. Never infer
approval from vote arithmetic. Azure DevOps owns the final decision.

For no_known_blockers require a stable current source and target, successful
mergeStatus, complete successful reads of both collections and approved or
notApplicable outcomes for every enabled blocking evaluation. Empty collections
after successful exhaustive reads are valid. Every page must carry a
`value` array. A missing or null array leaves the evidence incomplete. Policy evaluations alone establish
which statuses are required. A standalone status without an iteration or a
matching policy is informational, with freshness and requirement marked unknown.
It cannot satisfy an evaluation. Missing blocking metadata, an unrecognized
required outcome or inaccessible evidence prevents completion. Treat queued
and running evaluations as pending and rejected or broken required ones as
blocked. Never treat a partial or forbidden collection as empty.

Only active PRs change draft state. Refuse conversion to draft with auto-complete
enabled until explicitly disabled. Enable auto-complete for the authenticated
user on published active PRs, require strategy and expected head. Explain it
can merge **future pushes** when policies pass. Disable explicitly, reject
strategy/head when disabling. Verify effective identity or absence on readback.
Gate the disable payload and draft PATCH on profile-specific evidence.
Completion requires a published active PR with auto-complete off and
no_known_blockers. Immediately before completion, require the checked merge
status, repositories, branch names and commit IDs to match the fresh PR.
Verify both live branch heads again. Compare expected_source_commit with current source ref
and PR lastMergeSourceCommit, send it as lastMergeSourceCommit.commitId.
Strategies are noFastForward, squash, rebase and rebaseMerge subject to
profile and policy. Set completionOptions.mergeStrategy, disable source deletion,
WorkItem transitions and bypass. No force flag. A successful PATCH can mean
accepted. Return pending until a read shows completed, or failed with merge
evidence. Reconcile with get_pull_request, never poll indefinitely.

## Transport and compatibility

Use configured collection base including any Server virtual directory.
Encode each segment and query parameter once. No user-provided host or
following URLs from results. Use the existing CA and token path, disable
redirects and implicit retries. Bound attempts to 10 seconds, operation to
30 seconds and JSON responses to 8 MiB decoded. Permit at most one retry per
transient read within budget respecting Retry-After. Limit concurrent reads
to four. The operation budget includes the wait for a read slot. Compute the
request timeout from the remaining budget after admission. Do not log bodies, code, comments, tokens or identity data.
Use Code read for discovery, Code read/write for Git mutations, Work Items
read/write for artifact changes. Validate Policy, identity and repository
permissions separately. Scope alone never establishes permission.

Use Services 7.1 and Server 6.0 defaults, explicit 7.0/7.1 overrides as
in the parent SRS. Pin per endpoint. R below means
`{project}/_apis/git/repositories/{repositoryId}`, Q means
`R/pullRequests/{pullRequestId}`. Version cells are targets, not tested support.

| Family | REST route and method | Services | Server 6.0 / 7.0 |
|---|---|---|---|
| Discovery | GET project Git repositories, R/refs with heads/ filter | 7.1 | verify each base |
| Authoring | GET project or R/pullRequests, POST R/pullRequests, GET/PATCH Q | 7.1 | verify base and optional fields |
| Discussion | GET/POST Q/threads, GET/PATCH thread, POST comments, PATCH/DELETE comment | 7.1 | verify base and anchor shape |
| Changes | GET Q/commits, Q/iterations, Q/iterations/{id}/changes, R/items | 7.1 | verify iteration support |
| Review | GET Q/reviewers, PUT/DELETE reviewer, GET Q/workitems | 7.1 | verify votes and required flag |
| Artifacts | GET/PATCH project WIT workitems/{id} | 7.1 | verify revision and URI |
| Checks | GET Q/statuses, project _apis/policy/evaluations | 7.1, 7.1-preview.1 respectively | verify each including preview |
| Identity | GET collection _apis/connectionData | verify preview | verify separately |

PR-1 targets both Services 7.1 and Server 6.0 for baseline authoring.
For a documented version, a version-specific Microsoft contract plus passing
positive and negative HTTP fixtures suffices to enable the operation. Record
the source, version and fixture provenance in tests. Synthetic fixtures establish
contract coverage only. For undocumented fields or a missing version contract,
require a sanitized successful exchange from that profile before enabling the
capability. Keep other operations available. Apply the same rule to 7.0 overrides.
No live access is required for offline development. Mark each unverified feature
explicitly in the release matrix and never describe fixture coverage as live E2E.

Policy artifact is `vstfs:///CodeReview/CodeReviewId/{projectId}/{pullRequestId}`.
Git artifact is `vstfs:///Git/PullRequestId/{projectId}/{repositoryId}/{pullRequestId}`.
Never interchange them. For each profile record request/response fixtures and
supported fields before enabling writes. Validate draft toggling, retargeting,
required reviewers, inline comparison IDs and auto-complete clearing explicitly.
Unavailable capability → unsupported_operation or unsupported_api_version.
No fallback write, no simulated success. Do not infer older support from 7.1.

## Results and failures

List operations return items and nullable next_cursor. Accept limit 1..100
(default 50) and cursor. Bind versioned cursors to scope, filters and comparison,
validate before use, never treat cursors as URLs. Use service continuation
tokens, skip/top or iteration nextSkip/nextTop as applicable. Slice bounded
unpaged responses locally, document live-list drift. A truncated page never
proves an item absent. Use stable IDs to reconcile.

CLI --json and MCP structuredContent share object envelopes. Success is
`{"ok":true,"data":{...}}`, failure carries ok=false, reason, safe detail,
hint and optional retry_after_seconds. CLI stdout on success, stderr on error,
exit 0 success, 1 operational failure, 2 clap usage, 3 missing confirmation.
MCP sets isError on operation failure. Closed input schemas, explicit output
schemas. Require confirm=true or --confirm where listed. Compare expected heads
immediately before writes. Ordinary field edits are last-writer-wins for supplied
fields. A preflight read provides no atomic lock.

Mutation responses include write_outcome. Use not_applied for local refusal,
proven rejection or unchanged success, applied for acknowledged writes,
unknown for ambiguous transport failure. Send once even on 429/5xx. Preserve
applied if acknowledgement is definitive but readback fails. Return resource
IDs when known. After uncertainty, list by source/target for creation, read
thread and match author/content for replies, inspect WorkItem relation for links,
otherwise read the target. Ambiguous matches require human reconciliation.

Reuse applicable [SRS section 9](SPEC.md) dashboard reason tokens.
Add duplicate_pull_request, invalid_transition, stale_source, stale_anchor,
identity_unavailable, ambiguous_relation, policy_blocked, checks_incomplete
and merge_conflict. Distinguish auth, permission, missing scope and throttling.
Treat all remote text as untrusted data, never agent instructions.

## Acceptance and release evidence

| Capability | Required positive and negative evidence |
|---|---|
| PR-1 | paged filter → create → detail → edit → abandon → reactivate, duplicate, empty patch, wrong repo, terminal state, lost POST |
| PR-2 | root → reply → edit → resolve → reopen → delete, foreign author, wrong parent, system text, lost reply |
| PR-3 | second push, rename, add/delete, both sides, stale anchor, binary and bounded large diff |
| PR-4 | preserve existing vote, all five caller votes, changed head, add/remove exact artifact, stale revision, derived association |
| PR-5 | draft/publish, optional failure, denied policies, conflict, enable/disable, stale SHA, accepted then completed or failed |

Each increment must exercise domain tests, fake ports, wiremock request counts
and body assertions, both binaries, schema_validation and mcp_stdio discovery.
Update Tool, handler, bootstrap, CLI command map, generated schemas, embedded
core workflow and PR reference, on-prem limitations, glossary and published
counts together. Existing tools must start with Git disabled. Keep live E2E
manual and separately authorized, using disposable branches and WorkItems.
Only report support actually observed per profile. No product code or generated
runtime schemas ship with this proposal.

## Microsoft REST references

- [Lifecycle](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-requests/update?view=azure-devops-rest-7.1) and [list](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-requests/get-pull-requests?view=azure-devops-rest-7.1)
- [Threads](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-threads/create?view=azure-devops-rest-7.1) and [comments](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-thread-comments?view=azure-devops-rest-7.1)
- [Iteration changes](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-iteration-changes/get?view=azure-devops-rest-7.1) and [items](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/items/get?view=azure-devops-rest-7.1)
- [Reviewers](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-reviewers/create-pull-request-reviewer?view=azure-devops-rest-7.1), [associations](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-work-items?view=azure-devops-rest-7.1) and [WIT patch](https://learn.microsoft.com/en-us/rest/api/azure/devops/wit/work-items/update?view=azure-devops-rest-7.1)
- [Statuses](https://learn.microsoft.com/en-us/rest/api/azure/devops/git/pull-request-statuses/list?view=azure-devops-rest-7.1) and [evaluations](https://learn.microsoft.com/en-us/rest/api/azure/devops/policy/evaluations/list?view=azure-devops-rest-7.1)
