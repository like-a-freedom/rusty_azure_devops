# Identify a pull request

Use `list_repositories` to resolve the repository in its project. Inspect existing source and target refs with `list_branches`. Search with `list_pull_requests` (active by default). Keep the filters unchanged when passing a returned cursor. Read the full state with `get_pull_request`.

Before `create_pull_request`, check the branch pair for an existing active request. Set `draft` explicitly when needed. After an uncertain creation search the same pair again. Use `update_pull_request` only for intended title, description or target changes.

Use `abandon_pull_request` only with explicit confirmation. An abandoned request retains its history. Use `reactivate_pull_request` to restore active status.

Inspect `list_pull_request_work_items` before changing associations. For a same-project WorkItem use `link_pull_request_work_item` or, after confirmation, `unlink_pull_request_work_item`. Verify the association and avoid removing unrelated relations.
