# Dashboard scope and revisions

Use `list_teams` for team scope. Call `list_dashboards` and keep the returned scope and dashboard ID together. Use `get_dashboard` to inspect layout. For a new dashboard, call `create_dashboard` once and keep its returned ID.

For widgets, look up the contribution ID, permitted sizes and configuration mode with `list_dashboard_widget_types`. Check free cells before `add_dashboard_widget`. Use `get_dashboard_widget` to read the widget revision and request settings only when necessary.

Use `update_dashboard` for dashboard metadata and `update_dashboard_widget` for a widget. Pass the current revision for the target. Refresh after conflicts and re-evaluate the change.

Before `delete_dashboard_widget` or `delete_dashboard`, verify the exact name, revision and user intent. Deleting a dashboard also removes its widgets. After a lost response, list or read the target before repeating a change.
