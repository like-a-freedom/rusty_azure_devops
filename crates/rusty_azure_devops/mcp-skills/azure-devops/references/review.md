# Review the current revision

1. Read the source commit with `get_pull_request`. Use `list_pull_request_iterations` and `list_pull_request_commits` for history. Select a change from `list_pull_request_changes` before requesting `get_pull_request_diff`. Report truncated or unavailable evidence.
2. Check `list_pull_request_threads` and `get_pull_request_thread` before posting. For `create_pull_request_thread`, omit the anchor for general feedback. Use verified file coordinates for inline feedback. Reply to an existing comment with `reply_pull_request_comment`.
3. Edit your own live text with `update_pull_request_comment`. Confirm before `delete_pull_request_comment`. Use `update_pull_request_thread` to resolve or reopen the discussion after verifying its state.
4. Check `list_pull_request_reviewers`. Use an identity GUID for `add_pull_request_reviewer`. Confirm before `remove_pull_request_reviewer`. Recheck the reviewed head before `vote_pull_request`, which changes the authenticated caller’s vote.
