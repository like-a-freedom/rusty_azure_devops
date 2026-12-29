# Pull requests

Azure Repos pull request operations share one result envelope with the
dashboard surface but use their own bounded REST client, API profile and
permissions. This reference covers repository and branch discovery, pull
request search, inspection, creation, metadata edits, lifecycle, review threads,
comment moderation, revision history, inline anchors, revision diffs, reviewer
assignments, Work Item links, voting, merge checks, draft publishing,
auto-complete and pull request completion.

The commands below are the operations the `list_repositories`,
`list_branches`, `list_pull_requests`, `get_pull_request`,
`create_pull_request`, `update_pull_request`, `abandon_pull_request`,
`reactivate_pull_request`, `list_pull_request_threads`,
`get_pull_request_thread`, `create_pull_request_thread`,
`reply_pull_request_comment`, `update_pull_request_comment`,
`delete_pull_request_comment`, `update_pull_request_thread`,
`list_pull_request_commits`, `list_pull_request_iterations`,
`list_pull_request_changes`, `get_pull_request_diff`,
`list_pull_request_reviewers`, `add_pull_request_reviewer`,
`remove_pull_request_reviewer`, `vote_pull_request`,
`list_pull_request_work_items`, `link_pull_request_work_item`,
`unlink_pull_request_work_item`, `get_pull_request_checks`,
`set_pull_request_draft`, `set_pull_request_auto_complete` and
`complete_pull_request` tools expose.

## Before anything else

Read the surface you are about to work with:

```bash
ado-cli status --json
ado-cli list-repositories --project '<PROJECT>' --json
ado-cli list-branches --project '<PROJECT>' --repository '<REPOSITORY>' --json
```

Scope is one project and one repository. A project selector is a name or
non-nil GUID; a repository selector is a name or non-nil GUID inside the
verified project. Names resolve to canonical GUIDs before branch reads, and a
supplied project GUID that does not match the returned project is refused with
`scope_unverified`. Never infer a repository from the local working tree;
discovery is remote and read-only.

## Finding and reading a pull request

```bash
ado-cli list-pull-requests --project 'Delivery' --repository 'Web App' --json
ado-cli list-pull-requests --project 'Delivery' --status all \
  --source feature/login --target main --json
ado-cli get-pull-request --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --json
```

- Search is active-only unless `--status` says otherwise. Use `--status all`
  to include abandoned and completed pull requests.
- Short branch names are normalized to `refs/heads/...`. Tags, `refs/pull/`
  and invalid Git ref names are refused before any request.
- Summaries carry the repository GUID, so a project-wide search tells you
  which `--repository` to pass to `get-pull-request`.
- A summary description is a preview. `description_truncated: true` means
  the full text needs `get-pull-request`.
- Cursors are bound to every filter. Change a filter and start from page one.
  Search pages are read live, so a pull request created between two pages can
  shift results. Reconcile by pull request ID.
- Forks: `fork_source_repository_id` is reported when Azure DevOps returns it.
  Later write operations refuse pull requests whose source repository is not
  verified.
- A missing pull request is `not_found`. A pull request the PAT cannot see
  may be reported the same way, so check the PAT scope before concluding it
  does not exist.

## Creating a pull request

```bash
ado-cli create-pull-request --project 'Delivery' --repository 'Web App' \
  --source feature/login --target main --title 'Add login' \
  --description 'Adds the login page' --json
```

- Source and target are branch names (short or full `refs/heads/...`),
  normalized and required to differ. Both branches must exist in the verified
  repository; a missing branch is `not_found` before any write.
- `--title` is 1..400 characters on one line; `--description` is literal
  Markdown up to 4000 characters; `--draft` creates a draft (default:
  published).
- Before writing, the command searches active pull requests for the exact
  branch pair. An existing one is refused with `duplicate_pull_request` and
  `write_outcome: not_applied`; no POST is sent.
- The create is one POST and is never retried. On success the envelope carries
  `write_outcome: applied` and the full new pull request.
- A 5xx, timeout or lost response is `write_outcome_unknown` with
  `write_outcome: unknown`. Do **not** repeat the create: run
  `list-pull-requests --project ... --status all --source <source> --target <target>`
  and use the pull request that matches, if any. A stale duplicate is abandoned
  later with the lifecycle commands, never re-created or deleted.
- A 2xx response whose body cannot be read is `write_result_unavailable` with
  `write_outcome: applied`. Search by branch pair to confirm the stored pull
  request before acting again.

## Editing a pull request

```bash
ado-cli update-pull-request --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --title 'Add login page' --json
ado-cli update-pull-request --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --description '' --target release/2 --json
```

- Supply at least one of `--title`, `--description` or `--target`. Only the
  supplied fields are sent; an empty `--description ''` clears the text.
- The source branch is immutable. `--target` is verified to exist and to
  differ from the source branch before the PATCH. A target equal to the current
  branch is ignored when other fields change and refused when it is the only
  change.
- Only an active pull request can be edited; a completed or abandoned one is
  refused with `invalid_transition`.
- The PATCH is sent once. A lost response is `write_outcome_unknown` with
  `write_outcome: unknown`; read the pull request and compare its fields before
  editing again. A conflict is `revision_conflict`; read and retry consciously.

## Abandoning and reactivating

```bash
ado-cli abandon-pull-request --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --confirm --json
ado-cli reactivate-pull-request --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --json
```

- Abandoning is the recovery for an unwanted creation: the pull request is
  kept, never deleted, and can be reactivated with the same ID.
- `abandon-pull-request` requires `--confirm`. Without it the command refuses
  with `confirmation_required`, exits 3 and does not read or write anything.
- Both operations send one status PATCH. A completed pull request is terminal:
  it cannot be abandoned or reactivated. A wrong-state transition is
  `invalid_transition` before the PATCH.
- A lost response is `write_outcome_unknown`; read the pull request and check
  its status before acting again.

## Review threads

```bash
ado-cli list-pull-request-threads --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --status active --json
ado-cli get-pull-request-thread --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --thread-id 7 --json
ado-cli create-pull-request-thread --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --content 'Please add a test' --json
```

- Threads carry IDs, status, authors, timestamps, parent links, comment type
  and any code anchor. Unknown upstream statuses are preserved.
- Deleted comment content is never returned. The comment tombstone and its
  parent link stay, so replies remain connected. Fully deleted threads are
  omitted unless `--include-deleted` is set.
- `--status` filters locally (`active`, `fixed`, `wont-fix`, `closed`,
  `by-design`, `pending`). Omit it to return every status. `--limit` and
  `--cursor` page the filtered list; the cursor is bound to the pull request,
  status and include-deleted choice.
- `create-pull-request-thread` posts one text root comment of 1..10000
  literal Markdown characters. Omit `--anchor-*` (`anchor` in MCP) for a
  general thread, or supply all nine anchor fields (`iteration`, `compare_to`,
  `change_tracking_id`, `path`, `side`, `start_line`, `start_offset`,
  `end_line`, `end_offset`) for an inline comment.
- Inline anchors use one-based ordered positions, `left` for old or `right`
  for new, and verify the latest iteration, tracking ID, side availability and
  matching file path before posting. Stale iterations fail with
  `stale_anchor` rather than silently falling back to a general thread;
  re-read threads after a push to observe moved positions. Discussion writes
  are allowed only while the pull request is active; otherwise the command
  refuses with `invalid_transition`.
- The POST is sent once. A lost response is `write_outcome_unknown`; read the
  threads and look for your root comment before posting again.

## Moderating comments

```bash
ado-cli reply-pull-request-comment --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --thread-id 9 --parent-comment-id 1 --content 'Thanks' --json
ado-cli update-pull-request-comment --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --thread-id 9 --comment-id 8 --content 'Updated' --json
ado-cli delete-pull-request-comment --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --thread-id 9 --comment-id 8 --confirm --json
```

- A reply must answer a live text comment that belongs to the addressed thread;
  a missing parent is `not_found`, a deleted parent or system event is
  `invalid_transition`.
- Edits and deletes are limited to the authenticated author's live text
  comments. Another author is `access_denied`; system events and deleted
  comments are `invalid_transition`. Ownership is read from `connectionData`;
  a missing identity is `identity_unavailable` before any write.
- `delete-pull-request-comment` requires `--confirm`, exits 3 without it and
  touches nothing. The confirmation result reports whether the comment or
  thread remained as a tombstone.
- Every write is sent once. A lost response is `write_outcome_unknown`; read the
  thread before repeating the write.

## Resolving and reopening threads

```bash
ado-cli update-pull-request-thread --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --thread-id 9 --status fixed --json
```

- `--status` accepts `active` (reopen), `fixed` (resolve), `wont-fix`,
  `closed`, `by-design` and `pending`. The PATCH carries only the status.
- The pull request must be active and the thread must not be deleted;
  otherwise the command refuses with `invalid_transition` before the PATCH.
- Replying never changes a thread's status. Resolve or reopen explicitly.
- A lost response is `write_outcome_unknown`; read the thread and check its
  status before repeating.

## Revision history

```bash
ado-cli list-pull-request-commits --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --json
ado-cli list-pull-request-iterations --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --json
ado-cli list-pull-request-changes --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --iteration 2 --compare-to 0 --json
ado-cli get-pull-request-diff --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --iteration 2 --compare-to 0 --change-tracking-id 3 --json
```

- Commits carry full SHA-1 IDs, author, committer, message and subject.
  Iterations carry their source, target and common commits.
- `list-pull-request-changes` compares `--iteration` with `--compare-to`, an
  earlier iteration, or `0` (default) for the common base. Each change carries
  a tracking ID, type, old and new paths, object IDs and folder flag.
- `get-pull-request-diff` fetches exact commit contents for one tracking ID and
  renders a deterministic UTF-8 unified diff with three context lines and final
  newline markers. Unrenderable or oversized changes (`binary`, `non_utf8`,
  `lfs`, `submodule`, `size_limit`, `work_limit`) return metadata and
  `omission_reason` rather than a truncated patch or unchanged report.
- Paging is local with `--limit` and `--cursor`; the cursor is bound to the
  pull request and, for changes, to the iteration comparison.
- Malformed commit or object IDs are refused as `upstream_rejected`.

## Reviewer assignments

```bash
ado-cli list-pull-request-reviewers --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --json
ado-cli add-pull-request-reviewer --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --reviewer-id '30000000-0000-4000-8000-000000000001' --json
ado-cli remove-pull-request-reviewer --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --reviewer-id '30000000-0000-4000-8000-000000000001' --confirm --json
```

- `add-pull-request-reviewer` requires an active pull request and an explicit
  reviewer GUID, defaulting to optional (`--required` omitted) with vote `0`.
  If the reviewer is already present with matching requiredness, their vote is
  preserved (`write_outcome: not_applied`); incompatible assignments are
  refused.
- `remove-pull-request-reviewer` requires `--confirm` and refuses
  policy-required reviewers or entries with an unavailable `is_required` flag.

## Voting as the authenticated reviewer

```bash
ado-cli vote-pull-request --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --vote approve --expected-source-commit <SHA1> --json
```

- `--vote` accepts `approve` (`10`), `approve_with_suggestions` (`5`),
  `reset` (`0`), `wait` (`-5`), and `reject` (`-10`).
- Caller identity comes strictly from `connectionData`; missing identity fails
  with `identity_unavailable`, and group/container impersonation is refused.
- Both the pull request source commit and the live source branch head must
  match `--expected-source-commit` before the PUT; mismatches fail with
  `stale_source` and zero writes.
- If a push lands during the vote, the receipt reports
  `head_changed_after_vote: true` and `observed_source_commit` without retrying
  or casting a second vote.

## Work Item links

```bash
ado-cli list-pull-request-work-items --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --json
ado-cli link-pull-request-work-item --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --work-item-id 77 --json
ado-cli unlink-pull-request-work-item --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --work-item-id 77 --confirm --json
```

- `link-pull-request-work-item` and `unlink-pull-request-work-item` verify that
  the Work Item belongs to the same project (`System.TeamProject`), check the
  pull request's canonical artifact URI, and patch WIT with a `/rev` test first
  so a concurrent Work Item edit fails with `revision_conflict` instead of
  removing an unrelated relation.
- Duplicate explicit links and already absent explicit relations return
  `write_outcome: not_applied` without sending a PATCH. Multiple matching
  relations are refused with `ambiguous_relation`.
- `unlink-pull-request-work-item` requires `--confirm` (exit 3 otherwise).
  Because commit messages can create Git-derived associations independently, the
  result reports `explicit_relation_present` separately from `git_associated`.

## Evaluating merge readiness and checks

```bash
ado-cli get-pull-request-checks --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --json
```

- `get-pull-request-checks` reads PR state, live source and target branch
  heads, PR statuses, and CodeReview policy evaluations independently,
  reporting `state` (`blocked` > `unknown` > `pending` > `no_known_blockers`).
- Policy evaluations alone determine required checks. Stale iteration statuses
  are excluded (`excluded_stale_statuses`), optional failed statuses stay
  visible without blocking, and forbidden or incomplete reads stay `unknown`
  with per-source errors preserved. Only an explicit empty array counts as
  an empty page.

## Draft publishing and auto-complete

```bash
ado-cli set-pull-request-draft --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --draft false --json
ado-cli set-pull-request-auto-complete --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --enabled true --strategy squash \
  --expected-source-commit '<40-HEX-SHA1>' --confirm --json
ado-cli set-pull-request-auto-complete --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --enabled false --confirm --json
```

- Only active pull requests can change draft state (`invalid_transition`
  otherwise). Converting an active pull request back to draft (`--draft true`)
  is refused while `auto_complete_set_by` is set; disable auto-complete
  explicitly first.
- `set-pull-request-auto-complete` requires `--confirm` (exit 3 otherwise) in
  both enable and disable modes. Enabling resolves the authenticated caller
  from `connectionData`, requires a published (`is_draft: false`) active PR,
  requires `--strategy` (`noFastForward`, `squash`, `rebase`, `rebaseMerge`) and
  verifies `--expected-source-commit` against both the PR and live source branch.
  Disabling forbids `--strategy` and `--expected-source-commit` and clears
  `autoCompleteSetBy` using the profile's verified clear encoding.
- Both enable and disable read back the pull request after patching to confirm
  the effective `auto_complete_set_by` identity or its absence (`write_result_unavailable`
  with `write_outcome: applied` if readback fails).
- **Future pushes:** enabling auto-complete leaves it armed across future
  pushes to the source branch and can merge the pull request automatically as
  soon as all required policies pass. Disable auto-complete explicitly before
  pushing experimental commits.

## Completing a pull request

```bash
ado-cli get-pull-request-checks --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --json
ado-cli complete-pull-request --project 'Delivery' --repository 'Web App' \
  --pull-request-id 42 --strategy squash \
  --expected-source-commit '<40-HEX-SHA1>' --confirm --json
```

- Completion requires `--confirm` (exit 3 otherwise), an active published pull
  request with auto-complete turned off, `state: no_known_blockers` from checks,
  an unchanged successful merge status, and unchanged source and target refs and commits. Both live branch heads must
  still match the checked commits immediately before the single PATCH.
- Branch deletion, Work Item transitions, and policy bypass are always
  disabled (`false`). There is no `--force` flag.
- An accepted completion can execute asynchronously on Azure DevOps and return
  `state: pending` without polling. Reconcile later with `get-pull-request`
  to observe `status: completed` (with `merge_commit_id`) or a merge failure
  (`merge_status: conflicts` / `rejectedByPolicy` / `failure`).
- After `write_outcome_unknown`, do **not** repeat `complete-pull-request`:
  read the pull request with `get-pull-request` first.

## Selecting branches

`list-branches` returns branches under `refs/heads/` only:

```bash
ado-cli list-branches --project 'Delivery' --repository 'Web App' \
  --prefix 'release/' --limit 50 --json
```

- `--prefix` takes a branch-name prefix, not a ref. `refs/heads/...`,
  `heads/...`, empty path components and invalid Git ref syntax are refused
  with `invalid_input`.
- The result keeps full `refs/heads/...` names and full 40-character SHA-1
  object IDs. Refs from other namespaces are never returned.
- If upstream reports a malformed ref, object ID or repository identity, the
  operation fails with `upstream_rejected`; it does not silently repair it.

## Paging and cursors

Lists return at most `limit` items (1..100, default 50) plus `next_cursor`.
Repository and branch discovery read upstream pages exhaustively, then slice
locally. Pull request search asks Azure DevOps for one `$skip`/`$top` window
per page. In both cases a short page never proves that an item is absent.

`next_cursor` is opaque and versioned. It is bound to the operation, API
version, resolved project (and repository), filter/prefix and offset. Treat
it as data:

- Pass it back unchanged as `--cursor` (CLI) or `cursor` (MCP).
- A cursor from another API profile, project, repository or prefix is
  refused with `invalid_input` before any branch read.
- Do not build, edit or store a cursor as a URL.
- `null` means this was the last page.

If a cursor is refused, restart from the first page and reconcile by GUID.
Do not retry with a modified token.

## API profiles and permissions

The pull request client defaults to Services `7.1` and Server `6.0`, and
accepts explicit `ADO_API_VERSION` values `6.0`, `7.0` or `7.1`. Each
endpoint family pins its own version; an unsupported value disables only the
pull request surface with `unsupported_api_version` while other commands keep
working. A version-specific contract plus synthetic positive and negative
fixtures enables a route; fixtures are not live-server acceptance, and no
capability is negotiated by retrying a write with another version.

Discovery reads need a PAT with **Code (Read)** for the target project and
repositories. Work Item or dashboard permissions do not grant repository
access. Treat a `401` as `unauthenticated` and a `403` as `access_denied`; a
missing repository is `not_found`, not a permission error.

## Failures and next steps

`--json` prints `{"ok":true,"data":...}` on stdout. Failures print
`{"ok":false,"reason","detail","hint","write_outcome"?,
"retry_after_seconds"?}` on stderr with stdout empty. MCP uses the same
object as structured content and sets `isError: true` on refusal. Exit codes
are 0 success, 1 runtime failure, 2 usage error and 3 confirmation required.

| Reason | Next step |
|---|---|
| `invalid_input` | Correct the named selector, limit, prefix or cursor; a cursor must match its original scope |
| `configuration_error` | Check the collection URL, token presence and CA settings |
| `unauthenticated` | Provide a valid PAT; for on-prem, include the collection path |
| `access_denied` | Grant the PAT **Code (Read)** for this project and repository |
| `not_found` | Re-list repositories in the verified project and use the returned GUID or exact name |
| `scope_unverified` | The project GUID does not match the returned project; verify the collection and selector |
| `unsupported_api_version` | Set `ADO_API_VERSION` to `6.0`, `7.0` or `7.1`; do not guess another version |
| `upstream_rejected` | Azure DevOps refused the route or returned unusable data; report the profile evidence instead of retrying blindly |
| `upstream_unavailable` | Azure DevOps was unreachable or failed; retry the read when service returns |
| `throttled` | Wait for `retry_after_seconds` when present, then read again |
| `response_too_large` | Narrow the request; the decoded response exceeded the 8 MiB limit |
| `duplicate_pull_request` | An active pull request already connects the branch pair; read it instead of creating another |
| `write_outcome_unknown` | The write may have been applied; read the target scope and reconcile before writing again |
| `write_result_unavailable` | The write was applied but not described; read the object by ID to confirm its state |
| `invalid_transition` | Only an active pull request can be edited; read its status first |
| `stale_source` | The source branch or pull request head moved since you observed it; re-read the pull request and inspect the new commits before retrying |
| `stale_anchor` | Read the latest iteration and its changes, then anchor to a current file, side and line |
| `revision_conflict` | The pull request or Work Item changed since it was read; read it again and reapply the intended edit |
| `ambiguous_relation` | Multiple matching pull request links exist on the Work Item; reconcile manually before retrying |
| `confirmation_required` | Re-run with the confirmation flag or `confirm=true` after checking the target |

## Recovery

- A rejected cursor means re-read from page one and reconcile by GUID rather
  than assuming the page is empty.
- A failed read changes nothing; there is no partial state to undo.
- An unknown create outcome is reconciled by searching the branch pair, never
  by repeating the create.
- Never delete or rewrite branch data as part of discovery recovery.
