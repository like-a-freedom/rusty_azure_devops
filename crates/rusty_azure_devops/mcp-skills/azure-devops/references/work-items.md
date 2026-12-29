# Find a WorkItem

Use `search_work_items` with `wiql` and a project or configured default. Omitting WIQL returns no matches. Request `details` only for fields. For a saved query use `get_query_results` with its URL or both `project` and `query_id`. Advance the offset by the IDs received until the total is reached or the page is empty.

Read one result with `get_work_item`. Request `include_description` for Markdown and `include_comments` for discussion. On Server, prefer `get_workitem_comments` over expanding Comments.

# Write and verify

- For `create_work_item`, include `project`, `type` and `fields` with `System.Title`. Send `System.Description` as HTML. On `comment_unconfirmed`, keep the returned `work_item_id` and inspect the discussion before posting missing comments. The WorkItem exists. If the reply is lost, search before creating again.
- For `update_work_item`, pass `id`, the observed revision as `expected_rev` and a JSON Patch array. To replace all tags, omit the patch and supply `tags`. Read back the changed fields.
- Use `manage_work_item_link` for a relation. Check its direction and type before removing it. For `Hyperlink` pass the full URL. If multiple Relations match, read with `relations_format: "urls"`. Use the pull request association tools for PR links.
- Use `add_comment` for WorkItem discussion. On Server an unsupported route may record the text in System.History. Inspect both discussion and history after a lost response. If paging fails, check the discussion in Azure DevOps before posting again.
