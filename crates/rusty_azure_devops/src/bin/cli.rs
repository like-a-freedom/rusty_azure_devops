use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::io::IsTerminal;

#[path = "cli/dashboard.rs"]
mod dashboard;
#[path = "cli/pull_request.rs"]
mod pull_request;

use rusty_azure_devops::domain::pull_request::{
    AbandonPullRequestParams, AddPullRequestReviewerParams, Anchor, AnchorSide,
    CompletePullRequestParams, CreatePullRequestParams, CreatePullRequestThreadParams,
    DeletePullRequestCommentParams, GetPullRequestChecksParams, GetPullRequestDiffParams,
    GetPullRequestParams, GetPullRequestThreadParams, LinkPullRequestWorkItemParams,
    ListBranchesParams, ListPullRequestChangesParams, ListPullRequestCommitsParams,
    ListPullRequestIterationsParams, ListPullRequestReviewersParams, ListPullRequestThreadsParams,
    ListPullRequestWorkItemsParams, ListPullRequestsParams, ListRepositoriesParams, MergeStrategy,
    PrError, PrWriteOutcome, PullRequestStatusFilter, PullRequestVote, ReactivatePullRequestParams,
    RemovePullRequestReviewerParams, ReplyPullRequestCommentParams,
    SetPullRequestAutoCompleteParams, SetPullRequestDraftParams, ThreadStatus,
    UnlinkPullRequestWorkItemParams, UpdatePullRequestCommentParams, UpdatePullRequestParams,
    UpdatePullRequestThreadParams, VotePullRequestParams,
};
use rusty_azure_devops::{
    CommandError, DashboardOperations, LoginParams, build_create_work_item_params, config::Config,
    create_modules, domain::*, escape_terminal_inline, format_add_comment_result, format_comments,
    format_create_result, format_link_result, format_list_projects, format_query_results,
    format_search, format_status, format_work_item, parse_work_item_id, run_login, run_logout,
};

fn parse_key_value(s: &str) -> Result<(String, Value), String> {
    s.split_once('=')
        .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
        .ok_or_else(|| {
            format!(
                "invalid --field format: '{}'. Expected KEY=VALUE (e.g. --field 'System.Tags=urgent')",
                s
            )
        })
}

fn parse_relation(s: &str) -> Result<RelationDto, String> {
    let mut url = None;
    let mut rel = None;
    let mut comment = None;
    for part in s.split(',') {
        let (k, v) = part.split_once('=').ok_or_else(|| {
            format!(
                "invalid --relation format: '{}'. Expected key=value pairs (e.g. --relation 'url=...,rel=System.LinkTypes.Related')",
                s
            )
        })?;
        match k.trim() {
            "url" => url = Some(v.trim().to_string()),
            "rel" => rel = Some(v.trim().to_string()),
            "comment" => comment = Some(v.trim().to_string()),
            unknown => {
                return Err(format!(
                    "unknown key '{}' in --relation. Expected: url, rel, comment",
                    unknown
                ));
            }
        }
    }
    let url = url.ok_or_else(|| format!("--relation missing required key 'url': {}", s))?;
    let rel = rel.ok_or_else(|| format!("--relation missing required key 'rel': {}", s))?;
    Ok(RelationDto {
        url,
        rel,
        attributes: comment.map(|c| RelationAttributes { comment: Some(c) }),
    })
}

/// Manage Azure DevOps work items, queries, and dashboards.
#[derive(Parser)]
#[command(
    name = "ado-cli",
    version,
    about = "Manage Azure DevOps work items, queries, and dashboards",
    after_help = "Start with 'ado-cli login'. Find usage guides with 'ado-cli skills list'."
)]
struct Cli {
    /// Personal Access Token. Overrides ADO_TOKEN env var and config.yaml.
    /// Use ADO_TOKEN to keep the token out of command arguments.
    #[arg(long, global = true)]
    token: Option<String>,

    /// Base URL of Azure DevOps Server (e.g. https://tfs.example.com/tfs/DefaultCollection).
    /// Overrides ADO_BASE_URL env var and config.yaml.
    #[arg(long, global = true)]
    base_url: Option<String>,

    /// Print machine-readable JSON.
    #[arg(long, global = true, default_value_t = false)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Save connection settings and a personal access token.
    ///
    /// Missing credentials prompt on a terminal. In automation, use ADO_TOKEN or --token-stdin.
    Login {
        /// Base URL (e.g. https://tfs.example.com/tfs/DefaultCollection or https://dev.azure.com/myorg).
        /// Falls back to ADO_BASE_URL env, then prompts (TTY only).
        #[arg(long)]
        base_url: Option<String>,

        /// Personal Access Token. Falls back to ADO_TOKEN env, then prompts (hidden input, TTY only).
        /// Prefer ADO_TOKEN env or --token-stdin in automation: argv is visible in `ps` and shell history.
        #[arg(long, conflicts_with = "token_stdin")]
        token: Option<String>,

        /// Read the PAT from stdin (e.g. `echo "$PAT" | ado-cli login --token-stdin ...`).
        /// Preferred over --token in scripts/agents.
        #[arg(long)]
        token_stdin: bool,

        /// Organization name (cloud only; saved as ado_organization).
        #[arg(long)]
        organization: Option<String>,

        /// Default project (saved as ado_default_project; used when commands omit --project).
        #[arg(long)]
        project: Option<String>,

        /// REST API version override (e.g. '6.0'; saved as ado_api_version).
        #[arg(long)]
        api_version: Option<String>,

        /// Path to custom CA certificate (PEM/DER) for on-prem servers (saved as ado_ca_cert).
        #[arg(long)]
        ca_cert: Option<String>,

        /// Overwrite existing config without error.
        #[arg(long)]
        force: bool,

        /// Skip server validation (save without a network call).
        #[arg(long)]
        no_verify: bool,
    },

    /// Delete the saved connection settings and token.
    Logout {},

    /// Check connectivity, project count, and the configured default project.
    Status {
        /// Show non-sensitive config: token presence, base URL, default project.
        #[arg(long)]
        show_secrets: bool,

        /// List all project names (default: only project count).
        #[arg(long)]
        include_projects: bool,
    },

    /// List Azure DevOps projects with optional pagination.
    ListProjects {
        /// Number of projects to skip (pagination). Use with --limit.
        #[arg(long)]
        offset: Option<usize>,

        /// Maximum number of projects to return.
        #[arg(long)]
        limit: Option<usize>,
    },

    /// Read a work item by ID.
    ///
    /// For Azure DevOps Server, use --comments for discussion and choose either --expand or --fields.
    GetWorkItem {
        /// Work item ID (integer).
        id: String,

        /// Comma-separated field names (e.g. 'System.Title,System.State').
        /// Default: id,rev,type,state,title,assignee,dates,tags,team project.
        /// Use '*' (with quotes) to return ALL fields.
        #[arg(long, value_delimiter = ',')]
        fields: Option<Vec<String>>,

        /// Azure API $expand value: 'relations', 'Comments', or 'All'.
        #[arg(long)]
        expand: Option<String>,

        /// Fetch discussion thread (comments).
        #[arg(long)]
        comments: bool,

        /// Include System.Description as Markdown.
        #[arg(long)]
        description: bool,

        /// Relation format: 'ids' (numeric work item IDs) or 'urls' (full API URLs).
        #[arg(long, value_parser = ["ids", "urls"])]
        format: Option<String>,
    },

    /// Create a work item.
    ///
    /// For field names and examples, run ado-cli skills get core --ref references/fields.md.
    CreateWorkItem {
        /// Project name (e.g. 'MyProject'). List projects first.
        #[arg(long)]
        project: String,

        /// Work item type (e.g. Task, Bug, Requirement, User Story, Epic, Feature, Issue).
        #[arg(long)]
        r#type: String,

        /// Title (System.Title). Required.
        #[arg(long)]
        title: String,

        /// Description text (System.Description). Markdown is auto-converted to HTML.
        #[arg(long)]
        description: Option<String>,

        /// Set a field by reference name: KEY=VALUE.
        /// Repeatable: --field 'System.Tags=urgent' --field 'System.AreaPath=Project\Team'.
        #[arg(long = "field", value_name = "KEY=VALUE", value_parser = parse_key_value)]
        field_args: Vec<(String, Value)>,

        /// Add a relation at creation time: key=value pairs (url, rel, comment).
        /// Repeatable: --relation 'url=https://...,rel=System.LinkTypes.Related,comment=linked'.
        /// Note: URLs must not contain commas (split on commas for key=value parsing).
        #[arg(long = "relation", value_name = "key=value,...", value_parser = parse_relation)]
        relations: Vec<RelationDto>,

        /// Add a discussion comment at creation time.
        /// Repeatable: --comment 'text here'.
        #[arg(long = "comment")]
        comments: Vec<String>,
    },

    /// Update a work item by ID.
    ///
    /// Pass the observed revision with --expected-rev to guard against concurrent edits.
    UpdateWorkItem {
        /// Work item ID (integer).
        id: String,

        /// JSON Patch array for operations such as adding relations.
        #[arg(long)]
        patch: Option<String>,

        /// Set a field value (generates 'replace' op): KEY=VALUE.
        /// Repeatable. Combined with --patch (field ops run first, patch can override).
        #[arg(long = "field", value_name = "KEY=VALUE", value_parser = parse_key_value)]
        field_args: Vec<(String, Value)>,

        /// Expected current revision for optimistic concurrency.
        /// If the work item was modified since you read it, the update fails.
        #[arg(long)]
        expected_rev: Option<u64>,
    },

    /// Add or remove a relation from a work item to another work item or a URL.
    ManageLink {
        /// Action: 'add' or 'remove'.
        action: String,

        /// Source work item ID (integer).
        source_id: String,

        /// Target work item ID (integer) or URL (for Hyperlink or Remote links).
        target: String,

        /// Relation type name (e.g. 'System.LinkTypes.Related', 'Hierarchy-Forward', 'Hyperlink').
        /// Defaults to 'Related' when omitted.
        #[arg(long)]
        link_type: Option<String>,

        /// Comment text for the relation.
        #[arg(long)]
        comment: Option<String>,
    },

    /// Search work items with WIQL. Returns IDs by default.
    Search {
        /// Project name. Defaults to configured default project if omitted.
        project: Option<String>,

        /// WIQL query, such as SELECT [System.Id] FROM WorkItems WHERE [System.State] = 'Active'.
        /// Supply a query to return matching work items.
        #[arg(long)]
        wiql: Option<String>,

        /// Return full work item records (id, type, state, title, assignee) instead of just IDs.
        /// Combine with --description to include System.Description.
        #[arg(long)]
        details: bool,

        /// Maximum number of results to return.
        #[arg(long, default_value_t = 100)]
        limit: usize,

        /// Include System.Description in details (HTML converted to Markdown).
        #[arg(long)]
        description: bool,

        /// Relation format in details: 'ids' (numeric work item IDs) or 'urls' (full API URLs).
        #[arg(long, value_parser = ["ids", "urls"])]
        format: Option<String>,
    },

    /// Read a work item’s discussion.
    Comments {
        /// Work item ID (integer).
        id: String,
    },

    /// Post a work item comment.
    ///
    /// On Azure DevOps Server, the comment may be recorded in System.History when the Comments API is unavailable.
    AddComment {
        /// Work item ID (integer).
        id: String,

        /// Comment text to post.
        text: String,
    },

    /// Run a saved query by URL or by project and query ID. Returns work item IDs.
    GetQueryResults {
        /// Full query or query-edit URL for a saved query.
        #[arg(long)]
        url: Option<String>,

        /// Project name (required when using --query-id).
        #[arg(long)]
        project: Option<String>,

        /// Query GUID (requires --project).
        #[arg(long)]
        query_id: Option<String>,

        /// Number of IDs to skip (pagination).
        #[arg(long)]
        offset: Option<usize>,

        /// Maximum number of results to return (default: 200).
        #[arg(long)]
        limit: Option<usize>,
    },

    /// Dashboards: list visible teams and their IDs in a project.
    ListTeams {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Page offset (default: 0).
        #[arg(long)]
        offset: Option<u32>,

        /// Page size (default: 25, at most 100).
        #[arg(long)]
        limit: Option<u32>,
    },

    /// Dashboards: find dashboards by project, scope, or name.
    ///
    /// Carry the returned scope and ID forward, since names can repeat.
    ListDashboards {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Which scopes to include: all, project or team.
        #[arg(long, value_parser = ["all", "project", "team"], default_value = "all")]
        scope_kind: String,

        /// Team GUID. Only valid with --scope-kind team.
        #[arg(long)]
        team_id: Option<String>,

        /// Case-insensitive substring of the dashboard name.
        #[arg(long)]
        name_contains: Option<String>,

        /// Page offset (default: 0).
        #[arg(long)]
        offset: Option<u32>,

        /// Page size (default: 25, at most 100).
        #[arg(long)]
        limit: Option<u32>,
    },

    /// Dashboards: read metadata and a page of widget layout.
    GetDashboard {
        /// Dashboard GUID.
        dashboard_id: String,

        #[command(flatten)]
        scope: dashboard::ScopeArgs,

        /// Page offset over the widget layout (default: 0).
        #[arg(long)]
        offset: Option<u32>,

        /// Page size over the widget layout (default: 25, at most 100).
        #[arg(long)]
        limit: Option<u32>,
    },

    /// Dashboards: create an empty project or team dashboard.
    CreateDashboard {
        #[command(flatten)]
        scope: dashboard::ScopeArgs,

        /// Dashboard name, 1 to 128 characters.
        #[arg(long)]
        name: String,

        /// Description, up to 1024 characters; '' stores an empty one.
        #[arg(long)]
        description: Option<String>,

        /// Automatic refresh, true or false (default: false).
        #[arg(long, value_name = "true|false")]
        refresh_enabled: Option<bool>,
    },

    /// Dashboards: change the name, description, or refresh setting at an observed revision.
    UpdateDashboard {
        /// Dashboard GUID.
        dashboard_id: String,

        #[command(flatten)]
        scope: dashboard::ScopeArgs,

        /// The revision from get-dashboard.
        #[arg(long = "if-revision", value_name = "TOKEN")]
        expected_revision: String,

        /// New name.
        #[arg(long)]
        name: Option<String>,

        /// New description; '' clears it.
        #[arg(long)]
        description: Option<String>,

        /// Automatic refresh, true or false.
        #[arg(long, value_name = "true|false")]
        refresh_enabled: Option<bool>,
    },

    /// Dashboards: delete a dashboard and all its widgets.
    ///
    /// Use --confirm-name in scripts or with --json.
    DeleteDashboard {
        /// Dashboard GUID.
        dashboard_id: String,

        #[command(flatten)]
        scope: dashboard::ScopeArgs,

        /// The delete revision from get-dashboard.
        #[arg(long = "if-delete-revision", value_name = "TOKEN")]
        expected_delete_revision: String,

        /// The exact observed dashboard name.
        #[arg(long)]
        confirm_name: Option<String>,
    },

    /// Dashboards: find widget contribution IDs, allowed sizes, and configuration modes in the project catalog.
    ListDashboardWidgetTypes {
        /// Canonical project GUID.
        #[arg(long)]
        project_id: String,

        /// Case-insensitive substring of the type name.
        #[arg(long)]
        search: Option<String>,

        /// Include types the catalog marks hidden or disabled.
        #[arg(long)]
        include_unavailable: bool,

        /// Page offset (default: 0).
        #[arg(long)]
        offset: Option<u32>,

        /// Page size (default: 25, at most 100).
        #[arg(long)]
        limit: Option<u32>,
    },

    /// Dashboards: read a widget and its revision. Request settings only when needed.
    GetDashboardWidget {
        /// Dashboard GUID.
        dashboard_id: String,

        /// Widget GUID.
        widget_id: String,

        #[command(flatten)]
        scope: dashboard::ScopeArgs,

        /// Return the opaque settings payload.
        #[arg(long)]
        include_settings: bool,
    },

    /// Dashboards: add a catalog widget at a grid position.
    ///
    /// Run list-dashboard-widget-types first.
    AddDashboardWidget {
        /// Dashboard GUID.
        dashboard_id: String,

        #[command(flatten)]
        scope: dashboard::ScopeArgs,

        /// Global contribution ID from the catalog.
        #[arg(long)]
        contribution_id: String,

        /// Widget name, 1 to 128 characters.
        #[arg(long)]
        name: String,

        /// Grid row, 0 to 999.
        #[arg(long)]
        row: i32,

        /// Grid column, 0 to 999.
        #[arg(long)]
        column: i32,

        /// Height in cells, 1 to 1000.
        #[arg(long)]
        rows: i32,

        /// Width in cells, 1 to 1000.
        #[arg(long)]
        columns: i32,

        #[command(flatten)]
        configuration: dashboard::SettingsArgs,
    },

    /// Dashboards: rename, move, resize, or configure a widget at an observed revision.
    UpdateDashboardWidget {
        /// Dashboard GUID.
        dashboard_id: String,

        /// Widget GUID.
        widget_id: String,

        #[command(flatten)]
        scope: dashboard::ScopeArgs,

        /// The widget revision from get-dashboard.
        #[arg(long = "if-revision", value_name = "TOKEN")]
        expected_revision: String,

        /// New name.
        #[arg(long)]
        name: Option<String>,

        /// New grid row; requires --column.
        #[arg(long, requires = "column")]
        row: Option<i32>,

        /// New grid column; requires --row.
        #[arg(long, requires = "row")]
        column: Option<i32>,

        /// New height in cells; requires --columns.
        #[arg(long, requires = "columns")]
        rows: Option<i32>,

        /// New width in cells; requires --rows.
        #[arg(long, requires = "rows")]
        columns: Option<i32>,

        #[command(flatten)]
        configuration: dashboard::UpdateConfigurationArgs,
    },

    /// Dashboards: remove a widget after confirming its exact name and revision.
    DeleteDashboardWidget {
        /// Dashboard GUID.
        dashboard_id: String,

        /// Widget GUID.
        widget_id: String,

        #[command(flatten)]
        scope: dashboard::ScopeArgs,

        /// The widget revision from get-dashboard.
        #[arg(long = "if-revision", value_name = "TOKEN")]
        expected_revision: String,

        /// Exact widget name. Required in scripts or with --json.
        #[arg(long)]
        confirm_name: Option<String>,
    },

    /// Pull requests: list Git repositories in a project.
    ListRepositories {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Page size (default: 50, at most 100).
        #[arg(long)]
        limit: Option<u32>,

        /// Opaque continuation cursor from a previous call.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// Pull requests: list branches under refs/heads/ in a repository.
    ListBranches {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Branch name prefix under refs/heads/ (for example release/).
        #[arg(long)]
        prefix: Option<String>,

        /// Page size (default: 50, at most 100).
        #[arg(long)]
        limit: Option<u32>,

        /// Opaque continuation cursor from a previous call.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// Pull requests: search pull requests in a project or repository.
    ListPullRequests {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Restrict the search to one repository (name or GUID).
        #[arg(long)]
        repository: Option<String>,

        /// Status filter: active (default), abandoned, completed or all.
        #[arg(long, value_enum)]
        status: Option<CliPullRequestStatus>,

        /// Author identity GUID.
        #[arg(long)]
        creator_id: Option<String>,

        /// Reviewer identity GUID.
        #[arg(long)]
        reviewer_id: Option<String>,

        /// Source branch, short or full (refs/heads/...).
        #[arg(long)]
        source: Option<String>,

        /// Target branch, short or full (refs/heads/...).
        #[arg(long)]
        target: Option<String>,

        /// Page size (default: 50, at most 100).
        #[arg(long)]
        limit: Option<u32>,

        /// Opaque continuation cursor from a previous call.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// Pull requests: read one pull request by ID.
    GetPullRequest {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,
    },

    /// Pull requests: create a pull request between two existing branches.
    CreatePullRequest {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Existing source branch, short or full (refs/heads/...).
        #[arg(long)]
        source: String,

        /// Existing target branch, short or full (refs/heads/...).
        #[arg(long)]
        target: String,

        /// Pull request title.
        #[arg(long)]
        title: String,

        /// Description as literal Markdown.
        #[arg(long)]
        description: Option<String>,

        /// Create the pull request as a draft.
        #[arg(long)]
        draft: bool,
    },

    /// Pull requests: edit the title, description or target of a pull request.
    UpdatePullRequest {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// New title; omit to keep the current one.
        #[arg(long)]
        title: Option<String>,

        /// New description as literal Markdown; empty clears it.
        #[arg(long)]
        description: Option<String>,

        /// New target branch, short or full (refs/heads/...).
        #[arg(long)]
        target: Option<String>,
    },

    /// Pull requests: abandon an active pull request (kept, not deleted).
    AbandonPullRequest {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Confirm abandoning the pull request. Without it the request is refused.
        #[arg(long)]
        confirm: bool,
    },

    /// Pull requests: reactivate an abandoned pull request.
    ReactivatePullRequest {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,
    },

    /// Pull requests: list review threads of a pull request.
    ListPullRequestThreads {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Status filter: active, fixed, wont-fix, closed, by-design or pending.
        #[arg(long, value_enum)]
        status: Option<CliThreadStatus>,

        /// Include fully deleted threads.
        #[arg(long)]
        include_deleted: bool,

        /// Page size (default: 50, at most 100).
        #[arg(long)]
        limit: Option<u32>,

        /// Opaque continuation cursor from a previous call.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// Pull requests: read one review thread.
    GetPullRequestThread {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Thread ID.
        #[arg(long)]
        thread_id: u32,
    },

    /// Pull requests: start a general or inline review thread with one text comment.
    CreatePullRequestThread {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Root comment as literal Markdown.
        #[arg(long)]
        content: String,

        /// Inline anchor: positive iteration ID reviewed (all nine --anchor-* flags required together).
        #[arg(long)]
        anchor_iteration: Option<u32>,

        /// Inline anchor: earlier iteration compared against, or 0 for common base.
        #[arg(long)]
        anchor_compare_to: Option<u32>,

        /// Inline anchor: positive change tracking ID from list-pull-request-changes.
        #[arg(long)]
        anchor_change_tracking_id: Option<u32>,

        /// Inline anchor: file path matching the chosen side.
        #[arg(long)]
        anchor_path: Option<String>,

        /// Inline anchor: diff side (`left` or `right`).
        #[arg(long, value_enum)]
        anchor_side: Option<CliAnchorSide>,

        /// Inline anchor: one-based start line.
        #[arg(long)]
        anchor_start_line: Option<u32>,

        /// Inline anchor: one-based start offset.
        #[arg(long)]
        anchor_start_offset: Option<u32>,

        /// Inline anchor: one-based end line.
        #[arg(long)]
        anchor_end_line: Option<u32>,

        /// Inline anchor: one-based end offset.
        #[arg(long)]
        anchor_end_offset: Option<u32>,
    },

    /// Pull requests: reply to a review comment.
    ReplyPullRequestComment {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Thread ID.
        #[arg(long)]
        thread_id: u32,

        /// Comment ID inside the thread that this reply answers.
        #[arg(long)]
        parent_comment_id: u32,

        /// Reply as literal Markdown.
        #[arg(long)]
        content: String,
    },

    /// Pull requests: edit one of your review comments.
    UpdatePullRequestComment {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Thread ID.
        #[arg(long)]
        thread_id: u32,

        /// Comment ID inside the thread.
        #[arg(long)]
        comment_id: u32,

        /// New comment as literal Markdown.
        #[arg(long)]
        content: String,
    },

    /// Pull requests: delete one of your review comments.
    DeletePullRequestComment {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Thread ID.
        #[arg(long)]
        thread_id: u32,

        /// Comment ID inside the thread.
        #[arg(long)]
        comment_id: u32,

        /// Confirm deleting the comment. Without it the request is refused.
        #[arg(long)]
        confirm: bool,
    },

    /// Pull requests: resolve, reopen or retag a review thread.
    UpdatePullRequestThread {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Thread ID.
        #[arg(long)]
        thread_id: u32,

        /// New thread status: active, fixed, wont-fix, closed, by-design or pending.
        #[arg(long, value_enum)]
        status: CliThreadStatus,
    },

    /// Pull requests: list the commits that belong to a pull request.
    ListPullRequestCommits {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Page size (default: 50, at most 100).
        #[arg(long)]
        limit: Option<u32>,

        /// Opaque continuation cursor from a previous call.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// Pull requests: list the iterations of a pull request.
    ListPullRequestIterations {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Page size (default: 50, at most 100).
        #[arg(long)]
        limit: Option<u32>,

        /// Opaque continuation cursor from a previous call.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// Pull requests: list the changes of an iteration comparison.
    ListPullRequestChanges {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Iteration to compare, at least 1.
        #[arg(long)]
        iteration: u32,

        /// Earlier iteration to compare against; 0 (default) is the common base.
        #[arg(long)]
        compare_to: Option<u32>,

        /// Page size (default: 50, at most 100).
        #[arg(long)]
        limit: Option<u32>,

        /// Opaque continuation cursor from a previous call.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// Pull requests: render a bounded unified diff for one tracked change.
    GetPullRequestDiff {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Iteration to inspect, at least 1.
        #[arg(long)]
        iteration: u32,

        /// Earlier iteration to compare against; 0 (default) is the common base.
        #[arg(long)]
        compare_to: Option<u32>,

        /// Change tracking ID from `list-pull-request-changes`.
        #[arg(long)]
        change_tracking_id: u32,
    },

    /// Pull requests: list reviewers assigned to a pull request.
    ListPullRequestReviewers {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Page size (default: 50, at most 100).
        #[arg(long)]
        limit: Option<u32>,

        /// Opaque continuation cursor from a previous call.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// Pull requests: assign a reviewer GUID to an active pull request.
    AddPullRequestReviewer {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Reviewer identity GUID.
        #[arg(long)]
        reviewer_id: String,

        /// Mark the reviewer as required (`false` by default).
        #[arg(long)]
        required: bool,
    },

    /// Pull requests: remove an optional reviewer assignment.
    RemovePullRequestReviewer {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Reviewer identity GUID.
        #[arg(long)]
        reviewer_id: String,

        /// Confirm removing the reviewer.
        #[arg(long)]
        confirm: bool,
    },

    /// Pull requests: cast or reset the authenticated caller's reviewer vote.
    VotePullRequest {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Reviewer vote value.
        #[arg(long, value_enum)]
        vote: CliVote,

        /// Expected 40-character hexadecimal SHA-1 commit ID of the source head.
        #[arg(long)]
        expected_source_commit: String,
    },

    /// Pull requests: list WorkItems associated with a pull request.
    ListPullRequestWorkItems {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Page size (default: 50, at most 100).
        #[arg(long)]
        limit: Option<u32>,

        /// Opaque continuation cursor from a previous call.
        #[arg(long)]
        cursor: Option<String>,
    },

    /// Pull requests: link a same-project WorkItem to a pull request.
    LinkPullRequestWorkItem {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Same-project WorkItem ID.
        #[arg(long)]
        work_item_id: u32,
    },

    /// Pull requests: remove an explicit pull request link from a WorkItem.
    UnlinkPullRequestWorkItem {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Same-project WorkItem ID.
        #[arg(long)]
        work_item_id: u32,

        /// Confirm removing the explicit pull request relation.
        #[arg(long)]
        confirm: bool,
    },

    /// Pull requests: evaluate merge readiness, policies and statuses.
    GetPullRequestChecks {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,
    },

    /// Pull requests: publish a draft pull request or convert back to draft.
    SetPullRequestDraft {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// `false` publishes a draft PR; `true` converts an active PR back to draft.
        #[arg(long, action = clap::ArgAction::Set)]
        draft: bool,
    },

    /// Pull requests: enable or disable auto-complete for the authenticated user.
    SetPullRequestAutoComplete {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// `true` enables auto-complete; `false` disables it.
        #[arg(long, action = clap::ArgAction::Set)]
        enabled: bool,

        /// Merge strategy (required when enabling, forbidden when disabling).
        #[arg(long, value_enum)]
        strategy: Option<CliMergeStrategy>,

        /// Expected 40-character hexadecimal SHA-1 commit ID of the source head
        /// (required when enabling, forbidden when disabling).
        #[arg(long)]
        expected_source_commit: Option<String>,

        /// Confirm configuring pull request auto-complete.
        #[arg(long)]
        confirm: bool,
    },

    /// Pull requests: complete a verified, published active pull request.
    CompletePullRequest {
        /// Project name or GUID.
        #[arg(long)]
        project: String,

        /// Repository name or GUID.
        #[arg(long)]
        repository: String,

        /// Pull request ID.
        #[arg(long)]
        pull_request_id: u32,

        /// Merge strategy.
        #[arg(long, value_enum)]
        strategy: CliMergeStrategy,

        /// Expected 40-character hexadecimal SHA-1 commit ID of the source head.
        #[arg(long)]
        expected_source_commit: String,

        /// Optional merge commit message.
        #[arg(long)]
        merge_message: Option<String>,

        /// Confirm completing the pull request.
        #[arg(long)]
        confirm: bool,
    },

    /// Find and read built-in usage guides.
    Skills {
        #[command(subcommand)]
        command: Option<SkillsCommand>,
    },
}

/// The `skills` subcommands.
#[derive(Subcommand)]
enum SkillsCommand {
    /// List built-in guides and their purpose.
    List,

    /// Read the guide entry point.
    ///
    /// Use --ref to load a specific supporting file.
    Get {
        /// Skill name (e.g. 'core').
        name: String,

        /// Also print the skill's supporting files.
        #[arg(long, conflicts_with = "reference")]
        full: bool,

        /// Print one supporting file by its exact path (e.g. 'references/commands.md').
        #[arg(long = "ref", value_name = "PATH")]
        reference: Option<String>,
    },

    /// Show the source of the guide catalog.
    Path,
}

/// Route the commands that run before any credential check.
///
/// `login`/`logout` have no config yet on first run; `skills` reads no
/// server and no token at all — it serves content compiled into the binary.
async fn dispatch_before_credentials(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    match cli.command {
        Command::Login { .. } | Command::Logout {} => dispatch_auth(cli).await,
        Command::Skills { .. } => dispatch_skills(cli),
        // The guard in `main` only routes these three here.
        _ => unreachable!("dispatch_before_credentials called for another command"),
    }
}

/// Serve the built-in agent skills.
///
/// The catalog is content compiled into this binary; `skills` never touches
/// the network, `ADO_TOKEN`, or `config.yaml`.
fn dispatch_skills(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let json = cli.json;
    let command = match cli.command {
        Command::Skills { command } => command,
        _ => unreachable!("dispatch_skills called for a non-skills command"),
    };

    let catalog = match rusty_azure_devops::skills::catalog() {
        Ok(catalog) => catalog,
        Err(e) => {
            CommandError::from(e).report(json);
        }
    };

    match command {
        None | Some(SkillsCommand::List) => {
            if json {
                println!(
                    "{}",
                    rusty_azure_devops::skills::format::skill_list_json(&catalog)
                );
            } else {
                print!(
                    "{}",
                    rusty_azure_devops::skills::format::skill_list_human(&catalog)
                );
            }
        }
        Some(SkillsCommand::Get {
            name,
            full,
            reference,
        }) => {
            let skill = match catalog.get(&name) {
                Ok(skill) => skill,
                Err(e) => {
                    CommandError::from(e).report(json);
                }
            };
            if let Some(path) = reference {
                let file = match skill.file(&path) {
                    Ok(file) => file,
                    Err(e) => {
                        CommandError::from(e).report(json);
                    }
                };
                if json {
                    println!(
                        "{}",
                        rusty_azure_devops::skills::format::skill_file_json(skill, file)
                    );
                } else {
                    print!(
                        "{}",
                        rusty_azure_devops::skills::format::skill_file_human(skill, file)
                    );
                }
            } else if full {
                if json {
                    println!(
                        "{}",
                        rusty_azure_devops::skills::format::skill_full_json(skill)
                    );
                } else {
                    print!(
                        "{}",
                        rusty_azure_devops::skills::format::skill_full_human(skill)
                    );
                }
            } else if json {
                println!(
                    "{}",
                    rusty_azure_devops::skills::format::skill_detail_json(skill)
                );
            } else {
                print!(
                    "{}",
                    rusty_azure_devops::skills::format::skill_detail_human(skill)
                );
            }
        }
        Some(SkillsCommand::Path) => {
            let available: Vec<String> = catalog.skills.iter().map(|s| s.name.clone()).collect();
            if json {
                println!(
                    "{}",
                    rusty_azure_devops::skills::format::catalog_location_json(
                        &catalog.location,
                        &available
                    )
                );
            } else {
                print!(
                    "{}",
                    rusty_azure_devops::skills::format::catalog_location_human(
                        &catalog.location,
                        &available
                    )
                );
            }
        }
    }

    Ok(())
}

/// Auth dispatch: `login`/`logout` run before any credential check, because on
/// first run there is no config yet for `Config::load_with_overrides` to read.
async fn dispatch_auth(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    match cli.command {
        Command::Login {
            base_url,
            token,
            token_stdin,
            organization,
            project,
            api_version,
            ca_cert,
            force,
            no_verify,
        } => {
            match run_login(LoginParams {
                base_url,
                token,
                token_stdin,
                organization,
                project,
                api_version,
                ca_cert,
                force,
                no_verify,
            })
            .await
            {
                Ok(r) => {
                    if cli.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "ok": true,
                                "config_path": r.config_path,
                                "base_url": r.base_url,
                                "validated": r.validated,
                                "project_count": r.project_count,
                                "shadow_warning": r.shadow_warning,
                                "next": "ado-cli status --include-projects",
                            })
                        );
                    } else {
                        println!("Saved to {} (mode 0600).", r.config_path.display());
                        if r.validated {
                            println!(
                                "Validated against {} (projects: {}).",
                                r.base_url,
                                r.project_count.unwrap_or(0)
                            );
                        } else {
                            println!("Saved without validation (--no-verify).");
                        }
                        if let Some(w) = r.shadow_warning {
                            println!("{w}");
                        }
                        println!("Next: ado-cli status --include-projects");
                    }
                    Ok(())
                }
                Err(e) => e.report(cli.json),
            }
        }
        Command::Logout {} => match run_logout() {
            Ok(r) => {
                if cli.json {
                    println!(
                        "{}",
                        serde_json::json!({"ok": true, "removed": r.removed, "shadow_warning": r.shadow_warning})
                    );
                } else {
                    println!("Logged out (removed {}).", r.removed.display());
                    if let Some(w) = r.shadow_warning {
                        println!("{w}");
                    }
                }
                Ok(())
            }
            Err(e) => e.report(cli.json),
        },
        _ => unreachable!("auth dispatch called for a non-auth command"),
    }
}
/// Resolve the name a dashboard delete is confirmed with.
///
/// An interactive terminal is shown the target and asked to retype the name;
/// the shared operation then re-reads the dashboard and checks the name and the
/// snapshot again, so the prompt never substitutes for the server-side check.
async fn dashboard_delete_confirmation(
    dashboards: &DashboardOperations,
    scope: &dashboard::ScopeArgs,
    dashboard_id: &str,
    expected_delete_revision: &str,
    confirm_name: Option<String>,
    json: bool,
) -> String {
    if confirm_name.is_none() && !json && std::io::stdin().is_terminal() {
        let preview = dashboards
            .get_dashboard(GetDashboardParams {
                scope: scope.to_scope(),
                dashboard_id: dashboard_id.to_string(),
                offset: None,
                limit: Some(1),
            })
            .await
            .unwrap_or_else(|error| CommandError::from(error).report(json));
        dashboard::require_matching_revision(
            expected_delete_revision,
            preview.dashboard.delete_revision.as_deref(),
            "dashboard delete snapshot",
        )
        .unwrap_or_else(|error| error.report(json));
        let dashboard = preview.dashboard;
        let prompt = format!(
            "About to delete dashboard: {}\nID: {}\nScope: {}\nDelete revision: {}\nWidgets to delete: {}",
            escape_terminal_inline(&dashboard.name),
            escape_terminal_inline(&dashboard.dashboard_id),
            dashboard::scope_label(&dashboard.scope),
            escape_terminal_inline(expected_delete_revision),
            dashboard.widget_count.unwrap_or(0),
        );
        let typed = dashboard::confirm_name(None, Some(prompt))
            .await
            .unwrap_or_else(|error| error.report(json));
        return typed;
    }
    dashboard::confirm_name(confirm_name, None)
        .await
        .unwrap_or_else(|error| error.report(json))
}

/// Same for a widget delete: the preview reads the widget so the prompt can
/// name it, and the operation re-reads it afterwards.
async fn widget_delete_confirmation(
    dashboards: &DashboardOperations,
    scope: &dashboard::ScopeArgs,
    dashboard_id: &str,
    widget_id: &str,
    expected_revision: &str,
    confirm_name: Option<String>,
    json: bool,
) -> String {
    if confirm_name.is_none() && !json && std::io::stdin().is_terminal() {
        let preview = dashboards
            .get_dashboard_widget(GetDashboardWidgetParams {
                scope: scope.to_scope(),
                dashboard_id: dashboard_id.to_string(),
                widget_id: widget_id.to_string(),
                include_settings: None,
            })
            .await
            .unwrap_or_else(|error| CommandError::from(error).report(json));
        dashboard::require_matching_revision(
            expected_revision,
            preview.widget.revision.as_deref(),
            "widget",
        )
        .unwrap_or_else(|error| error.report(json));
        let widget = preview.widget;
        let prompt = format!(
            "About to delete widget: {}\nID: {}\nDashboard: {}\nScope: {}\nRevision: {}",
            escape_terminal_inline(&widget.name),
            escape_terminal_inline(&widget.widget_id),
            escape_terminal_inline(&widget.dashboard_id),
            dashboard::scope_label(&widget.scope),
            escape_terminal_inline(expected_revision),
        );
        let typed = dashboard::confirm_name(None, Some(prompt))
            .await
            .unwrap_or_else(|error| error.report(json));
        return typed;
    }
    dashboard::confirm_name(confirm_name, None)
        .await
        .unwrap_or_else(|error| error.report(json))
}

fn validate_dashboard_scope(command: &Command) -> Option<String> {
    let scope = match command {
        Command::GetDashboard { scope, .. }
        | Command::CreateDashboard { scope, .. }
        | Command::UpdateDashboard { scope, .. }
        | Command::DeleteDashboard { scope, .. }
        | Command::GetDashboardWidget { scope, .. }
        | Command::AddDashboardWidget { scope, .. }
        | Command::UpdateDashboardWidget { scope, .. }
        | Command::DeleteDashboardWidget { scope, .. } => Some(scope),
        _ => None,
    }?;
    scope.validate().err()
}

/// Status filter values for `list-pull-requests`.
#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum CliPullRequestStatus {
    Active,
    Abandoned,
    Completed,
    All,
}

impl From<CliPullRequestStatus> for PullRequestStatusFilter {
    fn from(status: CliPullRequestStatus) -> Self {
        match status {
            CliPullRequestStatus::Active => Self::Active,
            CliPullRequestStatus::Abandoned => Self::Abandoned,
            CliPullRequestStatus::Completed => Self::Completed,
            CliPullRequestStatus::All => Self::All,
        }
    }
}

/// Thread status filter flags.
#[derive(Clone, Copy, clap::ValueEnum)]
enum CliThreadStatus {
    Active,
    Fixed,
    WontFix,
    Closed,
    ByDesign,
    Pending,
}

impl From<CliThreadStatus> for ThreadStatus {
    fn from(status: CliThreadStatus) -> Self {
        match status {
            CliThreadStatus::Active => Self::Active,
            CliThreadStatus::Fixed => Self::Fixed,
            CliThreadStatus::WontFix => Self::WontFix,
            CliThreadStatus::Closed => Self::Closed,
            CliThreadStatus::ByDesign => Self::ByDesign,
            CliThreadStatus::Pending => Self::Pending,
        }
    }
}

/// Inline anchor side flags.
#[derive(Clone, Copy, clap::ValueEnum)]
enum CliAnchorSide {
    Left,
    Right,
}

impl From<CliAnchorSide> for AnchorSide {
    fn from(side: CliAnchorSide) -> Self {
        match side {
            CliAnchorSide::Left => Self::Left,
            CliAnchorSide::Right => Self::Right,
        }
    }
}

/// Reviewer vote flags.
#[derive(Clone, Copy, clap::ValueEnum)]
enum CliVote {
    Approve,
    #[value(name = "approve_with_suggestions", alias = "approve-with-suggestions")]
    ApproveWithSuggestions,
    Reset,
    Wait,
    Reject,
}

impl From<CliVote> for PullRequestVote {
    fn from(vote: CliVote) -> Self {
        match vote {
            CliVote::Approve => Self::Approve,
            CliVote::ApproveWithSuggestions => Self::ApproveWithSuggestions,
            CliVote::Reset => Self::Reset,
            CliVote::Wait => Self::Wait,
            CliVote::Reject => Self::Reject,
        }
    }
}

/// Merge strategy flags.
#[derive(Clone, Copy, clap::ValueEnum)]
enum CliMergeStrategy {
    #[value(
        name = "noFastForward",
        alias = "no-fast-forward",
        alias = "no_fast_forward"
    )]
    NoFastForward,
    Squash,
    Rebase,
    #[value(name = "rebaseMerge", alias = "rebase-merge", alias = "rebase_merge")]
    RebaseMerge,
}

impl From<CliMergeStrategy> for MergeStrategy {
    fn from(strategy: CliMergeStrategy) -> Self {
        match strategy {
            CliMergeStrategy::NoFastForward => Self::NoFastForward,
            CliMergeStrategy::Squash => Self::Squash,
            CliMergeStrategy::Rebase => Self::Rebase,
            CliMergeStrategy::RebaseMerge => Self::RebaseMerge,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_anchor_from_flags(
    iteration: Option<u32>,
    compare_to: Option<u32>,
    change_tracking_id: Option<u32>,
    path: Option<String>,
    side: Option<CliAnchorSide>,
    start_line: Option<u32>,
    start_offset: Option<u32>,
    end_line: Option<u32>,
    end_offset: Option<u32>,
) -> Result<Option<Anchor>, PrError> {
    let any_set = iteration.is_some()
        || compare_to.is_some()
        || change_tracking_id.is_some()
        || path.is_some()
        || side.is_some()
        || start_line.is_some()
        || start_offset.is_some()
        || end_line.is_some()
        || end_offset.is_some();
    if !any_set {
        return Ok(None);
    }
    let missing = [
        iteration.is_none().then_some("--anchor-iteration"),
        compare_to.is_none().then_some("--anchor-compare-to"),
        change_tracking_id
            .is_none()
            .then_some("--anchor-change-tracking-id"),
        path.is_none().then_some("--anchor-path"),
        side.is_none().then_some("--anchor-side"),
        start_line.is_none().then_some("--anchor-start-line"),
        start_offset.is_none().then_some("--anchor-start-offset"),
        end_line.is_none().then_some("--anchor-end-line"),
        end_offset.is_none().then_some("--anchor-end-offset"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if !missing.is_empty() {
        return Err(PrError::invalid_input(
            "anchor",
            format!(
                "all nine --anchor-* flags are required together; missing {}",
                missing.join(", ")
            ),
        )
        .with_write_outcome(PrWriteOutcome::NotApplied));
    }
    Ok(Some(Anchor {
        iteration: iteration.unwrap_or_default(),
        compare_to: compare_to.unwrap_or_default(),
        change_tracking_id: change_tracking_id.unwrap_or_default(),
        path: path.unwrap_or_default(),
        side: side.map(AnchorSide::from).unwrap_or(AnchorSide::Right),
        start_line: start_line.unwrap_or_default(),
        start_offset: start_offset.unwrap_or_default(),
        end_line: end_line.unwrap_or_default(),
        end_offset: end_offset.unwrap_or_default(),
    }))
}

fn is_rest_command(command: &Command) -> bool {
    match command {
        Command::ListTeams { .. }
        | Command::ListDashboards { .. }
        | Command::GetDashboard { .. }
        | Command::CreateDashboard { .. }
        | Command::UpdateDashboard { .. }
        | Command::DeleteDashboard { .. }
        | Command::ListDashboardWidgetTypes { .. }
        | Command::GetDashboardWidget { .. }
        | Command::AddDashboardWidget { .. }
        | Command::UpdateDashboardWidget { .. }
        | Command::DeleteDashboardWidget { .. }
        | Command::ListRepositories { .. }
        | Command::ListBranches { .. }
        | Command::ListPullRequests { .. }
        | Command::GetPullRequest { .. }
        | Command::CreatePullRequest { .. }
        | Command::UpdatePullRequest { .. }
        | Command::AbandonPullRequest { .. }
        | Command::ReactivatePullRequest { .. }
        | Command::ListPullRequestThreads { .. }
        | Command::GetPullRequestThread { .. }
        | Command::CreatePullRequestThread { .. }
        | Command::ReplyPullRequestComment { .. }
        | Command::UpdatePullRequestComment { .. }
        | Command::DeletePullRequestComment { .. }
        | Command::UpdatePullRequestThread { .. }
        | Command::ListPullRequestCommits { .. }
        | Command::ListPullRequestIterations { .. }
        | Command::ListPullRequestChanges { .. }
        | Command::GetPullRequestDiff { .. }
        | Command::ListPullRequestReviewers { .. }
        | Command::AddPullRequestReviewer { .. }
        | Command::RemovePullRequestReviewer { .. }
        | Command::VotePullRequest { .. }
        | Command::ListPullRequestWorkItems { .. }
        | Command::LinkPullRequestWorkItem { .. }
        | Command::UnlinkPullRequestWorkItem { .. }
        | Command::GetPullRequestChecks { .. }
        | Command::SetPullRequestDraft { .. }
        | Command::SetPullRequestAutoComplete { .. }
        | Command::CompletePullRequest { .. } => true,
        Command::Login { .. }
        | Command::Logout { .. }
        | Command::Skills { .. }
        | Command::Status { .. }
        | Command::ListProjects { .. }
        | Command::GetWorkItem { .. }
        | Command::CreateWorkItem { .. }
        | Command::UpdateWorkItem { .. }
        | Command::ManageLink { .. }
        | Command::Search { .. }
        | Command::Comments { .. }
        | Command::AddComment { .. }
        | Command::GetQueryResults { .. } => false,
    }
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    match run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {}", escape_terminal_inline(&error.to_string()));
            std::process::ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();

    // `login`/`logout`/`skills` must run before credential loading: the first
    // two have no config yet, and `skills` reads no server and no token.
    if matches!(
        cli.command,
        Command::Login { .. } | Command::Logout {} | Command::Skills { .. }
    ) {
        return dispatch_before_credentials(cli).await;
    }

    if let Some(detail) = validate_dashboard_scope(&cli.command) {
        dashboard::invalid_input(detail).report(cli.json);
    }

    let rest_command = is_rest_command(&cli.command);
    let config = match Config::load_with_overrides(cli.token.as_deref(), cli.base_url.as_deref()) {
        Ok(config) => config,
        Err(error) if rest_command => CommandError::new(
            "configuration_error",
            error.to_string(),
            "Check the endpoint, token and optional CA settings, then retry.".to_string(),
        )
        .report(cli.json),
        Err(error) => return Err(error.into()),
    };
    let modules = match create_modules(&config) {
        Ok(modules) => modules,
        Err(error) if rest_command => CommandError::new(
            "configuration_error",
            error,
            "Check the endpoint, token and optional CA settings, then retry.".to_string(),
        )
        .report(cli.json),
        Err(error) => return Err(error.into()),
    };
    let work_items = modules.work_items;
    let links = modules.links;
    let comments = modules.comments;
    let projects = modules.projects;
    let queries = modules.queries;
    let dashboards = modules.dashboards;
    let pull_requests = modules.pull_requests;

    match cli.command {
        // Auth and skills commands are dispatched before credential loading
        // (see the guard at the top of main): reaching them here means the
        // guard was bypassed.
        Command::Login { .. } | Command::Logout {} => {
            unreachable!("auth commands are dispatched before credential loading")
        }
        Command::Skills { .. } => {
            unreachable!("skills is dispatched before credential loading")
        }
        Command::Status {
            show_secrets,
            include_projects,
        } => {
            let result = projects
                .get_status(GetStatusParams {
                    show_secrets: Some(show_secrets),
                    include_projects: Some(include_projects),
                })
                .await?;
            format_status(&result, cli.json);
        }
        Command::ListProjects { offset, limit } => {
            let result = projects
                .list_projects(ListProjectsParams { offset, limit })
                .await?;
            format_list_projects(&result, cli.json);
        }
        Command::GetWorkItem {
            id,
            fields,
            expand,
            comments,
            description,
            format,
        } => {
            let result = work_items
                .get_work_item(GetWorkItemParams {
                    id: Some(parse_work_item_id(&id)),
                    fields,
                    expand,
                    include_comments: Some(comments),
                    include_description: Some(description),
                    relations_format: format.as_deref().map(|f| match f {
                        "urls" => RelationsFormat::Urls,
                        _ => RelationsFormat::Ids,
                    }),
                })
                .await?;
            format_work_item(&result, cli.json);
        }
        Command::CreateWorkItem {
            project,
            r#type,
            title,
            description,
            field_args,
            relations,
            comments,
        } => {
            let field_map: std::collections::BTreeMap<String, Value> =
                field_args.into_iter().collect();
            let params = build_create_work_item_params(
                project,
                r#type,
                title,
                description,
                field_map,
                relations,
                comments,
            )?;
            let result = work_items.create_work_item(params).await?;
            format_create_result(&result, cli.json);
        }
        Command::UpdateWorkItem {
            id,
            patch,
            expected_rev,
            field_args,
        } => {
            let patch_value: serde_json::Value = if !field_args.is_empty() || patch.is_some() {
                let mut ops: Vec<Value> = Vec::new();
                for (k, v) in &field_args {
                    let converted = if k == "System.Description" {
                        convert_description_value(v)
                    } else {
                        v.clone()
                    };
                    ops.push(
                        json!({"op":"replace","path": format!("/fields/{}",k),"value": converted}),
                    );
                }
                if let Some(p) = patch {
                    let parsed: Vec<Value> = serde_json::from_str(&p)
                        .map_err(|e| format!("invalid JSON patch: {}", e))?;
                    ops.extend(parsed);
                }
                serde_json::Value::Array(ops)
            } else {
                return Err("missing: provide --field KEY=VALUE or --patch JSON".into());
            };
            let result = work_items
                .update_work_item(UpdateWorkItemParams {
                    id: parse_work_item_id(&id),
                    patch: Some(patch_value),
                    tags: None,
                    expected_rev,
                })
                .await?;
            format_work_item(&result, cli.json);
        }
        Command::ManageLink {
            action,
            source_id,
            target,
            link_type,
            comment,
        } => {
            let attributes = comment.map(|c| json!({"comment": c}));
            let result = links
                .manage_work_item_link(ManageWorkItemLinkParams {
                    action,
                    source_id: parse_work_item_id(&source_id),
                    target: parse_work_item_id(&target),
                    link_type,
                    attributes,
                })
                .await?;
            format_link_result(&result, cli.json);
        }
        Command::Search {
            project,
            wiql,
            details,
            limit,
            description,
            format,
        } => {
            let result = work_items
                .search_work_items(SearchWorkItemsParams {
                    project,
                    wiql,
                    details: Some(details),
                    limit: Some(limit),
                    include_description: Some(description),
                    relations_format: format.as_deref().map(|f| match f {
                        "urls" => RelationsFormat::Urls,
                        _ => RelationsFormat::Ids,
                    }),
                })
                .await?;
            format_search(&result, cli.json);
        }
        Command::Comments { id } => {
            let result = comments
                .get_workitem_comments(GetWorkitemCommentsParams {
                    id: parse_work_item_id(&id),
                })
                .await?;
            format_comments(&result, cli.json);
        }
        Command::AddComment { id, text } => {
            let result = comments
                .add_comment(AddCommentParams {
                    id: parse_work_item_id(&id),
                    text,
                })
                .await?;
            format_add_comment_result(&result, cli.json);
        }
        Command::GetQueryResults {
            url,
            project,
            query_id,
            offset,
            limit,
        } => {
            let result = queries
                .get_query(GetQueryParams {
                    url,
                    project,
                    query_id,
                    offset,
                    limit,
                })
                .await?;
            format_query_results(&result, cli.json);
        }
        Command::ListTeams {
            project,
            offset,
            limit,
        } => {
            dashboard::report(
                dashboards
                    .list_teams(ListTeamsParams {
                        project,
                        offset,
                        limit,
                    })
                    .await,
                cli.json,
                dashboard::teams,
            );
        }
        Command::ListDashboards {
            project,
            scope_kind,
            team_id,
            name_contains,
            offset,
            limit,
        } => {
            let scope_kind = match scope_kind.as_str() {
                "project" => ScopeKind::Project,
                "team" => ScopeKind::Team,
                _ => ScopeKind::All,
            };
            dashboard::report(
                dashboards
                    .list_dashboards(ListDashboardsParams {
                        project,
                        scope_kind: Some(scope_kind),
                        team_id,
                        name_contains,
                        offset,
                        limit,
                    })
                    .await,
                cli.json,
                dashboard::dashboards,
            );
        }
        Command::GetDashboard {
            dashboard_id,
            scope,
            offset,
            limit,
        } => {
            dashboard::report(
                dashboards
                    .get_dashboard(GetDashboardParams {
                        scope: scope.to_scope(),
                        dashboard_id,
                        offset,
                        limit,
                    })
                    .await,
                cli.json,
                dashboard::dashboard,
            );
        }
        Command::CreateDashboard {
            scope,
            name,
            description,
            refresh_enabled,
        } => {
            dashboard::report(
                dashboards
                    .create_dashboard(CreateDashboardParams {
                        scope: scope.to_scope(),
                        name,
                        description,
                        refresh_enabled,
                    })
                    .await,
                cli.json,
                dashboard::dashboard_created,
            );
        }
        Command::UpdateDashboard {
            dashboard_id,
            scope,
            expected_revision,
            name,
            description,
            refresh_enabled,
        } => {
            dashboard::report(
                dashboards
                    .update_dashboard(UpdateDashboardParams {
                        scope: scope.to_scope(),
                        dashboard_id,
                        expected_revision,
                        changes: DashboardChanges {
                            name,
                            description,
                            refresh_enabled,
                        },
                    })
                    .await,
                cli.json,
                dashboard::dashboard_updated,
            );
        }
        Command::DeleteDashboard {
            dashboard_id,
            scope,
            expected_delete_revision,
            confirm_name,
        } => {
            let shown_revision = expected_delete_revision.clone();
            let confirm_name = dashboard_delete_confirmation(
                &dashboards,
                &scope,
                &dashboard_id,
                &expected_delete_revision,
                confirm_name,
                cli.json,
            )
            .await;
            dashboard::report(
                dashboards
                    .delete_dashboard(DeleteDashboardParams {
                        scope: scope.to_scope(),
                        dashboard_id,
                        expected_delete_revision,
                        confirm_name,
                    })
                    .await,
                cli.json,
                |result| dashboard::dashboard_deleted_with_revision(result, &shown_revision),
            );
        }
        Command::ListDashboardWidgetTypes {
            project_id,
            search,
            include_unavailable,
            offset,
            limit,
        } => {
            dashboard::report(
                dashboards
                    .list_dashboard_widget_types(ListDashboardWidgetTypesParams {
                        project_id,
                        search,
                        include_unavailable: Some(include_unavailable),
                        offset,
                        limit,
                    })
                    .await,
                cli.json,
                dashboard::widget_types,
            );
        }
        Command::GetDashboardWidget {
            dashboard_id,
            widget_id,
            scope,
            include_settings,
        } => {
            dashboard::report(
                dashboards
                    .get_dashboard_widget(GetDashboardWidgetParams {
                        scope: scope.to_scope(),
                        dashboard_id,
                        widget_id,
                        include_settings: Some(include_settings),
                    })
                    .await,
                cli.json,
                dashboard::widget,
            );
        }
        Command::AddDashboardWidget {
            dashboard_id,
            scope,
            contribution_id,
            name,
            row,
            column,
            rows,
            columns,
            configuration,
        } => {
            let configuration = configuration
                .for_add()
                .await
                .unwrap_or_else(|detail| dashboard::invalid_input(detail).report(cli.json));
            let uses_default_settings = configuration.is_none();
            dashboard::report(
                dashboards
                    .add_dashboard_widget(AddDashboardWidgetParams {
                        scope: scope.to_scope(),
                        dashboard_id,
                        contribution_id,
                        name,
                        position: dashboard::position(row, column),
                        size: dashboard::size(rows, columns),
                        configuration,
                    })
                    .await,
                cli.json,
                |result| dashboard::widget_added(result, uses_default_settings),
            );
        }
        Command::UpdateDashboardWidget {
            dashboard_id,
            widget_id,
            scope,
            expected_revision,
            name,
            row,
            column,
            rows,
            columns,
            configuration,
        } => {
            let configuration = configuration
                .for_update()
                .await
                .unwrap_or_else(|detail| dashboard::invalid_input(detail).report(cli.json));
            let position = match (row, column) {
                (Some(row), Some(column)) => Some(dashboard::position(row, column)),
                _ => None,
            };
            let size = match (rows, columns) {
                (Some(rows), Some(columns)) => Some(dashboard::size(rows, columns)),
                _ => None,
            };
            dashboard::report(
                dashboards
                    .update_dashboard_widget(UpdateDashboardWidgetParams {
                        scope: scope.to_scope(),
                        dashboard_id,
                        widget_id,
                        expected_revision,
                        changes: WidgetChanges {
                            name,
                            position,
                            size,
                            configuration,
                        },
                    })
                    .await,
                cli.json,
                dashboard::widget_updated,
            );
        }
        Command::DeleteDashboardWidget {
            dashboard_id,
            widget_id,
            scope,
            expected_revision,
            confirm_name,
        } => {
            let shown_revision = expected_revision.clone();
            let confirm_name = widget_delete_confirmation(
                &dashboards,
                &scope,
                &dashboard_id,
                &widget_id,
                &expected_revision,
                confirm_name,
                cli.json,
            )
            .await;
            dashboard::report(
                dashboards
                    .delete_dashboard_widget(DeleteDashboardWidgetParams {
                        scope: scope.to_scope(),
                        dashboard_id,
                        widget_id,
                        expected_revision,
                        confirm_name,
                    })
                    .await,
                cli.json,
                |result| dashboard::widget_deleted_with_revision(result, &shown_revision),
            );
        }
        Command::ListRepositories {
            project,
            limit,
            cursor,
        } => {
            pull_request::report(
                pull_requests
                    .list_repositories(ListRepositoriesParams {
                        project,
                        limit,
                        cursor,
                    })
                    .await,
                cli.json,
                pull_request::repositories,
            );
        }
        Command::ListBranches {
            project,
            repository,
            prefix,
            limit,
            cursor,
        } => {
            pull_request::report(
                pull_requests
                    .list_branches(ListBranchesParams {
                        project,
                        repository,
                        prefix,
                        limit,
                        cursor,
                    })
                    .await,
                cli.json,
                pull_request::branches,
            );
        }
        Command::ListPullRequests {
            project,
            repository,
            status,
            creator_id,
            reviewer_id,
            source,
            target,
            limit,
            cursor,
        } => {
            pull_request::report(
                pull_requests
                    .list_pull_requests(ListPullRequestsParams {
                        project,
                        repository,
                        status: status.map(PullRequestStatusFilter::from),
                        creator_id,
                        reviewer_id,
                        source,
                        target,
                        limit,
                        cursor,
                    })
                    .await,
                cli.json,
                pull_request::pull_request_summaries,
            );
        }
        Command::GetPullRequest {
            project,
            repository,
            pull_request_id,
        } => {
            pull_request::report(
                pull_requests
                    .get_pull_request(GetPullRequestParams {
                        project,
                        repository,
                        pull_request_id,
                    })
                    .await,
                cli.json,
                pull_request::pull_request_detail,
            );
        }
        Command::CreatePullRequest {
            project,
            repository,
            source,
            target,
            title,
            description,
            draft,
        } => {
            pull_request::report_write(
                pull_requests
                    .create_pull_request(CreatePullRequestParams {
                        project,
                        repository,
                        source,
                        target,
                        title,
                        description,
                        draft: draft.then_some(true),
                    })
                    .await,
                cli.json,
                pull_request::created,
            );
        }
        Command::UpdatePullRequest {
            project,
            repository,
            pull_request_id,
            title,
            description,
            target,
        } => {
            pull_request::report_write(
                pull_requests
                    .update_pull_request(UpdatePullRequestParams {
                        project,
                        repository,
                        pull_request_id,
                        title,
                        description,
                        target,
                    })
                    .await,
                cli.json,
                pull_request::updated,
            );
        }
        Command::AbandonPullRequest {
            project,
            repository,
            pull_request_id,
            confirm,
        } => {
            pull_request::report_write(
                pull_requests
                    .abandon_pull_request(AbandonPullRequestParams {
                        project,
                        repository,
                        pull_request_id,
                        confirm: confirm.then_some(true),
                    })
                    .await,
                cli.json,
                pull_request::updated,
            );
        }
        Command::ReactivatePullRequest {
            project,
            repository,
            pull_request_id,
        } => {
            pull_request::report_write(
                pull_requests
                    .reactivate_pull_request(ReactivatePullRequestParams {
                        project,
                        repository,
                        pull_request_id,
                    })
                    .await,
                cli.json,
                pull_request::updated,
            );
        }
        Command::ListPullRequestThreads {
            project,
            repository,
            pull_request_id,
            status,
            include_deleted,
            limit,
            cursor,
        } => {
            pull_request::report(
                pull_requests
                    .list_pull_request_threads(ListPullRequestThreadsParams {
                        project,
                        repository,
                        pull_request_id,
                        status: status.map(ThreadStatus::from),
                        include_deleted: include_deleted.then_some(true),
                        limit,
                        cursor,
                    })
                    .await,
                cli.json,
                pull_request::threads,
            );
        }
        Command::GetPullRequestThread {
            project,
            repository,
            pull_request_id,
            thread_id,
        } => {
            pull_request::report(
                pull_requests
                    .get_pull_request_thread(GetPullRequestThreadParams {
                        project,
                        repository,
                        pull_request_id,
                        thread_id,
                    })
                    .await,
                cli.json,
                pull_request::thread,
            );
        }
        Command::CreatePullRequestThread {
            project,
            repository,
            pull_request_id,
            content,
            anchor_iteration,
            anchor_compare_to,
            anchor_change_tracking_id,
            anchor_path,
            anchor_side,
            anchor_start_line,
            anchor_start_offset,
            anchor_end_line,
            anchor_end_offset,
        } => {
            let result = match build_anchor_from_flags(
                anchor_iteration,
                anchor_compare_to,
                anchor_change_tracking_id,
                anchor_path,
                anchor_side,
                anchor_start_line,
                anchor_start_offset,
                anchor_end_line,
                anchor_end_offset,
            ) {
                Ok(anchor) => {
                    pull_requests
                        .create_pull_request_thread(CreatePullRequestThreadParams {
                            project,
                            repository,
                            pull_request_id,
                            content,
                            anchor,
                        })
                        .await
                }
                Err(error) => Err(error),
            };
            pull_request::report_write(result, cli.json, pull_request::thread_created);
        }
        Command::ReplyPullRequestComment {
            project,
            repository,
            pull_request_id,
            thread_id,
            parent_comment_id,
            content,
        } => {
            pull_request::report_write(
                pull_requests
                    .reply_pull_request_comment(ReplyPullRequestCommentParams {
                        project,
                        repository,
                        pull_request_id,
                        thread_id,
                        parent_comment_id,
                        content,
                    })
                    .await,
                cli.json,
                pull_request::comment_created,
            );
        }
        Command::UpdatePullRequestComment {
            project,
            repository,
            pull_request_id,
            thread_id,
            comment_id,
            content,
        } => {
            pull_request::report_write(
                pull_requests
                    .update_pull_request_comment(UpdatePullRequestCommentParams {
                        project,
                        repository,
                        pull_request_id,
                        thread_id,
                        comment_id,
                        content,
                    })
                    .await,
                cli.json,
                pull_request::comment_updated,
            );
        }
        Command::DeletePullRequestComment {
            project,
            repository,
            pull_request_id,
            thread_id,
            comment_id,
            confirm,
        } => {
            pull_request::report_write(
                pull_requests
                    .delete_pull_request_comment(DeletePullRequestCommentParams {
                        project,
                        repository,
                        pull_request_id,
                        thread_id,
                        comment_id,
                        confirm: confirm.then_some(true),
                    })
                    .await,
                cli.json,
                pull_request::comment_deleted,
            );
        }
        Command::UpdatePullRequestThread {
            project,
            repository,
            pull_request_id,
            thread_id,
            status,
        } => {
            pull_request::report_write(
                pull_requests
                    .update_pull_request_thread(UpdatePullRequestThreadParams {
                        project,
                        repository,
                        pull_request_id,
                        thread_id,
                        status: ThreadStatus::from(status),
                    })
                    .await,
                cli.json,
                pull_request::thread_created,
            );
        }
        Command::ListPullRequestCommits {
            project,
            repository,
            pull_request_id,
            limit,
            cursor,
        } => {
            pull_request::report(
                pull_requests
                    .list_pull_request_commits(ListPullRequestCommitsParams {
                        project,
                        repository,
                        pull_request_id,
                        limit,
                        cursor,
                    })
                    .await,
                cli.json,
                pull_request::commits,
            );
        }
        Command::ListPullRequestIterations {
            project,
            repository,
            pull_request_id,
            limit,
            cursor,
        } => {
            pull_request::report(
                pull_requests
                    .list_pull_request_iterations(ListPullRequestIterationsParams {
                        project,
                        repository,
                        pull_request_id,
                        limit,
                        cursor,
                    })
                    .await,
                cli.json,
                pull_request::iterations,
            );
        }
        Command::ListPullRequestChanges {
            project,
            repository,
            pull_request_id,
            iteration,
            compare_to,
            limit,
            cursor,
        } => {
            pull_request::report(
                pull_requests
                    .list_pull_request_changes(ListPullRequestChangesParams {
                        project,
                        repository,
                        pull_request_id,
                        iteration,
                        compare_to,
                        limit,
                        cursor,
                    })
                    .await,
                cli.json,
                pull_request::changes,
            );
        }
        Command::GetPullRequestDiff {
            project,
            repository,
            pull_request_id,
            iteration,
            compare_to,
            change_tracking_id,
        } => {
            pull_request::report(
                pull_requests
                    .get_pull_request_diff(GetPullRequestDiffParams {
                        project,
                        repository,
                        pull_request_id,
                        iteration,
                        compare_to,
                        change_tracking_id,
                    })
                    .await,
                cli.json,
                pull_request::file_diff,
            );
        }
        Command::ListPullRequestReviewers {
            project,
            repository,
            pull_request_id,
            limit,
            cursor,
        } => {
            pull_request::report(
                pull_requests
                    .list_pull_request_reviewers(ListPullRequestReviewersParams {
                        project,
                        repository,
                        pull_request_id,
                        limit,
                        cursor,
                    })
                    .await,
                cli.json,
                pull_request::reviewers,
            );
        }
        Command::AddPullRequestReviewer {
            project,
            repository,
            pull_request_id,
            reviewer_id,
            required,
        } => {
            pull_request::report_write(
                pull_requests
                    .add_pull_request_reviewer(AddPullRequestReviewerParams {
                        project,
                        repository,
                        pull_request_id,
                        reviewer_id,
                        required: required.then_some(true),
                    })
                    .await,
                cli.json,
                pull_request::reviewer_written,
            );
        }
        Command::RemovePullRequestReviewer {
            project,
            repository,
            pull_request_id,
            reviewer_id,
            confirm,
        } => {
            pull_request::report_write(
                pull_requests
                    .remove_pull_request_reviewer(RemovePullRequestReviewerParams {
                        project,
                        repository,
                        pull_request_id,
                        reviewer_id,
                        confirm: confirm.then_some(true),
                    })
                    .await,
                cli.json,
                pull_request::reviewer_removed,
            );
        }
        Command::VotePullRequest {
            project,
            repository,
            pull_request_id,
            vote,
            expected_source_commit,
        } => {
            pull_request::report_write(
                pull_requests
                    .vote_pull_request(VotePullRequestParams {
                        project,
                        repository,
                        pull_request_id,
                        vote: PullRequestVote::from(vote),
                        expected_source_commit,
                    })
                    .await,
                cli.json,
                pull_request::vote_receipt,
            );
        }
        Command::ListPullRequestWorkItems {
            project,
            repository,
            pull_request_id,
            limit,
            cursor,
        } => {
            pull_request::report(
                pull_requests
                    .list_pull_request_work_items(ListPullRequestWorkItemsParams {
                        project,
                        repository,
                        pull_request_id,
                        limit,
                        cursor,
                    })
                    .await,
                cli.json,
                pull_request::work_items,
            );
        }
        Command::LinkPullRequestWorkItem {
            project,
            repository,
            pull_request_id,
            work_item_id,
        } => {
            pull_request::report_write(
                pull_requests
                    .link_pull_request_work_item(LinkPullRequestWorkItemParams {
                        project,
                        repository,
                        pull_request_id,
                        work_item_id,
                    })
                    .await,
                cli.json,
                pull_request::relation_state,
            );
        }
        Command::UnlinkPullRequestWorkItem {
            project,
            repository,
            pull_request_id,
            work_item_id,
            confirm,
        } => {
            pull_request::report_write(
                pull_requests
                    .unlink_pull_request_work_item(UnlinkPullRequestWorkItemParams {
                        project,
                        repository,
                        pull_request_id,
                        work_item_id,
                        confirm: confirm.then_some(true),
                    })
                    .await,
                cli.json,
                pull_request::relation_state,
            );
        }
        Command::GetPullRequestChecks {
            project,
            repository,
            pull_request_id,
        } => {
            pull_request::report(
                pull_requests
                    .get_pull_request_checks(GetPullRequestChecksParams {
                        project,
                        repository,
                        pull_request_id,
                    })
                    .await,
                cli.json,
                pull_request::checks,
            );
        }
        Command::SetPullRequestDraft {
            project,
            repository,
            pull_request_id,
            draft,
        } => {
            pull_request::report_write(
                pull_requests
                    .set_pull_request_draft(SetPullRequestDraftParams {
                        project,
                        repository,
                        pull_request_id,
                        draft,
                    })
                    .await,
                cli.json,
                pull_request::updated,
            );
        }
        Command::SetPullRequestAutoComplete {
            project,
            repository,
            pull_request_id,
            enabled,
            strategy,
            expected_source_commit,
            confirm,
        } => {
            pull_request::report_write(
                pull_requests
                    .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
                        project,
                        repository,
                        pull_request_id,
                        enabled,
                        strategy: strategy.map(Into::into),
                        expected_source_commit,
                        confirm: confirm.then_some(true),
                    })
                    .await,
                cli.json,
                pull_request::auto_complete_state,
            );
        }
        Command::CompletePullRequest {
            project,
            repository,
            pull_request_id,
            strategy,
            expected_source_commit,
            merge_message,
            confirm,
        } => {
            pull_request::report_write(
                pull_requests
                    .complete_pull_request(CompletePullRequestParams {
                        project,
                        repository,
                        pull_request_id,
                        strategy: strategy.into(),
                        expected_source_commit,
                        merge_message,
                        confirm: confirm.then_some(true),
                    })
                    .await,
                cli.json,
                pull_request::completion_receipt,
            );
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_relation_valid() {
        let r = parse_relation(
            "url=https://example.com/workItems/1,rel=System.LinkTypes.Related,comment=linked",
        )
        .unwrap();
        assert_eq!(r.url, "https://example.com/workItems/1");
        assert_eq!(r.rel, "System.LinkTypes.Related");
        assert_eq!(r.attributes.unwrap().comment.unwrap(), "linked");
    }

    #[test]
    fn parse_relation_minimal() {
        let r = parse_relation("url=https://example.com/workItems/1,rel=System.LinkTypes.Related")
            .unwrap();
        assert_eq!(r.url, "https://example.com/workItems/1");
        assert_eq!(r.rel, "System.LinkTypes.Related");
        assert!(r.attributes.is_none());
    }

    #[test]
    fn parse_relation_missing_url() {
        let err = parse_relation("rel=System.LinkTypes.Related").unwrap_err();
        assert!(err.contains("url"));
    }

    #[test]
    fn parse_relation_missing_rel() {
        let err = parse_relation("url=https://example.com/workItems/1").unwrap_err();
        assert!(err.contains("rel"));
    }

    #[test]
    fn parse_relation_unknown_key() {
        let err = parse_relation("url=https://example.com,rel=Foo,bogus=bar").unwrap_err();
        assert!(err.contains("bogus"));
    }

    #[test]
    fn parse_relation_no_equals() {
        let err = parse_relation("url,rel").unwrap_err();
        assert!(err.contains("key=value"));
    }
}
