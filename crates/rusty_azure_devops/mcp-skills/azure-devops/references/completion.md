# Decide whether to merge

Inspect `get_pull_request` and `get_pull_request_checks`. Record the current source commit. If the head changed, repeat review and readiness checks. Stop on blockers or unknown readiness.

- Use `set_pull_request_draft` to publish a draft or return it to draft state.
- Enable `set_pull_request_auto_complete` only with explicit approval covering future pushes. Verify the source commit, chosen merge strategy and saved setting.
- For immediate completion require a published active PR, auto-complete disabled and `no_known_blockers`. Pass the reviewed `expected_source_commit`, chosen strategy and explicit confirmation to `complete_pull_request`.

A pending merge is not a completed merge. Read the PR again to verify its status before reporting success. Never bypass policy or retry an uncertain completion blindly.
