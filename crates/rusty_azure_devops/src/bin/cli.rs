use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::io::IsTerminal;

#[path = "cli/dashboard.rs"]
mod dashboard;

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

/// Azure DevOps CLI client. Agent-first tool for work item, project, and
/// comment operations. All commands accept --json for machine-readable output.
/// Credentials: ado-cli login (recommended), --token flag, ADO_TOKEN env var, or config.yaml. See status.
#[derive(Parser)]
#[command(
    name = "ado-cli",
    version,
    about = "Azure DevOps CLI client",
    after_help = "Agent skills: run 'ado-cli skills list' to see built-in usage guides."
)]
struct Cli {
    /// Personal Access Token. Overrides ADO_TOKEN env var and config.yaml.
    /// Ali: set ADO_TOKEN env var to avoid passing --token every time.
    #[arg(long, global = true)]
    token: Option<String>,

    /// Base URL of Azure DevOps Server (e.g. https://tfs.example.com/tfs/DefaultCollection).
    /// Overrides ADO_BASE_URL env var and config.yaml.
    #[arg(long, global = true)]
    base_url: Option<String>,

    /// Output as JSON instead of human-readable text.
    #[arg(long, global = true, default_value_t = false)]
    json: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[doc = "Log in: save PAT + server URL to ~/.config/rusty_azure_devops/config.yaml.\nPrompts for missing --base-url / --token (TTY only, token input hidden).\nHeadless/agents: pass --base-url with --token, --token-stdin (pipe), or ADO_TOKEN env.\nValidates against the server before saving (skip with --no-verify).\nRefuses to overwrite an existing config without --force (exit 3).\nExit codes: 0 ok, 2 usage, 3 needs --force, 1 other failures.\n\nExamples:\n  ado-cli login\n  ado-cli login --base-url https://tfs.example.com/tfs/DefaultCollection\n  echo \"$PAT\" | ado-cli login --base-url https://host/tfs/Coll --token-stdin --json\n  ADO_TOKEN=pat123 ado-cli login --base-url https://host/tfs/Coll --no-verify\n  ado-cli login --base-url https://dev.azure.com/myorg --organization myorg --project Demo --force"]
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

    #[doc = "Log out: delete ~/.config/rusty_azure_devops/config.yaml."]
    Logout {},

    #[doc = "Get server status. Shows connection health, project count, and configured default project.\nAlso shows config with --show-secrets (token presence, base URL, default project)."]
    Status {
        /// Show non-sensitive config: token presence, base URL, default project.
        /// These are not secrets — safe to read.
        #[arg(long)]
        show_secrets: bool,

        /// List all project names (default: only project count).
        #[arg(long)]
        include_projects: bool,
    },

    #[doc = "List Azure DevOps team projects. Default returns all projects.\nUse --offset and --limit to page through large lists."]
    ListProjects {
        /// Number of projects to skip (pagination). Use with --limit.
        #[arg(long)]
        offset: Option<usize>,

        /// Maximum number of projects to return.
        #[arg(long)]
        limit: Option<usize>,
    },

    #[doc = "Get a work item by ID. Returns a curated set of fields by default:\nid, rev, type, state, title, assignee, dates, tags, team project.\nUse --fields to select specific fields, or --fields '*' for all.\nUse --description to include System.Description (HTML→Markdown).\nThe returned Markdown can be fed back via --description or\n--field 'System.Description=...' on create/update (auto-converted back to HTML).\nUse --comments to fetch the discussion thread.\nUse --expand 'relations' or --expand 'All' for Azure API expand.\n\nOn-prem TFS: --expand drops --fields (server limitation). Use --comments\ninstead of --expand 'Comments' (not supported on-prem)."]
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

        /// Include System.Description as Markdown (HTML converted to plain text).
        #[arg(long)]
        description: bool,

        /// Relation format: 'ids' (numeric work item IDs) or 'urls' (full API URLs).
        #[arg(long, value_parser = ["ids", "urls"])]
        format: Option<String>,
    },

    #[doc = "Create a work item in a project. Requires --project, --type, and --title.\nUse --field to set any work item field by reference name.\nUse --field multiple times to set multiple fields.\n\nCommon field reference names:\n  System.Title                       — title (also via --title)\n  System.Description                  — description (also via --description)\n  System.AssignedTo                   — assignee (e.g. 'user@example.com')\n  System.AreaPath                     — area path (e.g. 'Project\\\\Team')\n  System.IterationPath                — iteration path\n  System.Tags                         — semicolon-separated tags (e.g. 'urgent;ops')\n  Microsoft.VSTS.CMMI.RequirementType — 'Functional', 'Business Requirement', etc.\n  Custom.*                            — custom fields\n\nExamples:\n  ado-cli create-work-item --project MyProject --type Requirement --title 'Demo'\n  ado-cli create-work-item --project MyProject --type Task --title 'Fix' \\\n    --field 'System.Tags=urgent' \\\n    --field 'System.AreaPath=MyProject\\\\Team'"]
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

    #[doc = "Update a work item by ID. Use --field KEY=VALUE for simple field updates\n(repeatable), or --patch for arbitrary JSON Patch operations.\nUse --expected-rev to prevent overwriting concurrent edits.\n\nExamples:\n  ado-cli update-work-item 123 --field 'System.Tags=urgent'\n  ado-cli update-work-item 123 --field 'System.State=Resolved'\n  ado-cli update-work-item 123 --patch '[{\"op\":\"add\",\"path\":\"/relations/-\",\"value\":...}]'\n\nTip: --field generates 'replace' ops (works on existing fields).\n     For adding tags, use --field 'System.Tags=newtag' (overwrites existing tags)."]
    UpdateWorkItem {
        /// Work item ID (integer).
        id: String,

        /// JSON Patch array for complex updates (alternative to --field).
        /// Use for: adding relations, nested operations, or when --field is not enough.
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

    #[doc = "Manage work item links (relations).\nActions: 'add' (create a link) or 'remove' (delete a link from source to target).\nLink types: System.LinkTypes.Related, Hierarchy-Forward, Dependency-Forward,\nMicrosoft.VSTS.Common.Implementation, Hyperlink, etc.\n\nExamples:\n  ado-cli manage-link add 123 456 --link-type System.LinkTypes.Related\n  ado-cli manage-link add 123 456 --link-type Hierarchy-Forward --comment 'parent'\n  ado-cli manage-link remove 123 456"]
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

    #[doc = "Search work items using WIQL (Work Item Query Language).\nReturns IDs by default; add --details for full records.\nPROJECT defaults to the configured default project if omitted.\n\nExamples:\n  ado-cli search\n  ado-cli search MyProject --details\n  ado-cli search --wiql \"SELECT [Id] FROM WorkItems WHERE [State] = 'Active'\" --details\n  ado-cli search --wiql \"SELECT [Id] FROM WorkItems WHERE [System.Title] CONTAINS 'foo' AND [System.TeamProject] = 'MyProject'\""]
    Search {
        /// Project name. Defaults to configured default project if omitted.
        project: Option<String>,

        /// WIQL query string. Example: "SELECT [Id] FROM WorkItems WHERE [State] = 'Active'"
        /// When omitted, returns work items assigned to the caller (if supported).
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

    #[doc = "Get all comments (discussion thread) for a work item by ID.\nReturns comment text, author name, and creation date.\nRecommended on-prem: use 'comments' instead of --expand 'Comments'."]
    Comments {
        /// Work item ID (integer).
        id: String,
    },

    #[doc = "Add a discussion comment to a work item by ID.\nThe comment appears in the work item's discussion thread.\nOn-prem TFS: falls back to System.History field if the Comments API is unavailable.\n\nExamples:\n  ado-cli add-comment 123 'Build passed'\n  ado-cli add-comment 123 'Investigate flaky test in CI'"]
    AddComment {
        /// Work item ID (integer).
        id: String,

        /// Comment text to post.
        text: String,
    },

    #[doc = "Execute a saved Azure DevOps query by URL or (project, query_id).\nReturns work item IDs. Supports query URLs from both on-prem and cloud.\nAccepts both '.../_queries/query/GUID' and '.../_queries/query-edit/GUID' URL shapes.\n\nExamples:\n  ado-cli get-query-results --url 'https://host/Project/_queries/query/GUID'\n  ado-cli get-query-results --project MyProject --query-id '1c3ed7b3-...'\n  ado-cli get-query-results --url '...' --offset 200 --limit 100"]
    GetQueryResults {
        /// Full query URL (e.g. https://host/Project/_queries/query/GUID).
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

    #[doc = "Dashboards: list visible teams in a project.\nUse the returned team ID for --scope team on the other dashboard commands.\n\nExample:\n  ado-cli list-teams --project Delivery"]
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

    #[doc = "Dashboards: find visible dashboards by project, scope or name.\nTwo dashboards may share a name, so carry the scope and ID forward.\n\nExample:\n  ado-cli list-dashboards --project Delivery --name-contains release"]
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

    #[doc = "Dashboards: read dashboard metadata and a page of its widget layout.\nGet the revision before editing and the delete revision before deleting.\n\nExample:\n  ado-cli get-dashboard <ID> --project-id <UUID> --scope project"]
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

    #[doc = "Dashboards: create an empty project or team dashboard.\nA team scope is verified before the write, so a mistyped team creates nothing.\n\nExample:\n  ado-cli create-dashboard --project-id <UUID> --scope project --name 'Release sync'"]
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

    #[doc = "Dashboards: change name, description or automatic refresh at an observed revision.\nOmitted flags are preserved. An update that changes nothing writes nothing.\n\nExample:\n  ado-cli update-dashboard <ID> --project-id <UUID> --scope project --if-revision 7 --name 'Release sync 2027'"]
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

    #[doc = "Dashboards: delete a dashboard and all its widgets.\nRead it first and pass its exact name and observed delete revision.\nWithout --confirm-name, the CLI prompts only when stdin is a terminal and --json is off; otherwise it refuses.\n\nExample:\n  ado-cli delete-dashboard <ID> --project-id <UUID> --scope project --if-delete-revision <TOKEN> --confirm-name 'Release sync'"]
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

    #[doc = "Dashboards: list widget types reported by the project catalog.\nUse contribution_id as the write key; an entry without one is read-only.\nHidden and disabled types are excluded unless --include-unavailable.\n\nExample:\n  ado-cli list-dashboard-widget-types --project-id <UUID> --search 'Query Tile'"]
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

    #[doc = "Dashboards: inspect one widget and its revision.\nSettings are large and may contain user content, so they are returned only with --include-settings.\n\nExample:\n  ado-cli get-dashboard-widget <DASHBOARD_ID> <WIDGET_ID> --project-id <UUID> --scope project --include-settings"]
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

    #[doc = "Dashboards: add one catalog widget at fixed grid coordinates.\nLook up contribution_id, allowed sizes and configuration modes with list-dashboard-widget-types first.\nAn overlapping position is refused before the write.\n\nExample:\n  ado-cli add-dashboard-widget <DASHBOARD_ID> --project-id <UUID> --scope project --contribution-id <ID> --name 'Key requirements' --row 0 --column 0 --rows 1 --columns 1 --settings-file query-tile-settings.json"]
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

    #[doc = "Dashboards: rename, move, resize or reconfigure one widget at an observed revision.\nOmitted flags are preserved. Moves and resizes are checked against the grid. A resize also checks the catalog.\n\nExample:\n  ado-cli update-dashboard-widget <DASHBOARD_ID> <WIDGET_ID> --project-id <UUID> --scope project --if-revision 3 --row 1 --column 0"]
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

    #[doc = "Dashboards: remove one widget after confirming its exact name and revision.\nThe dashboard and the widget's source data stay.\n\nExample:\n  ado-cli delete-dashboard-widget <DASHBOARD_ID> <WIDGET_ID> --project-id <UUID> --scope project --if-revision 3 --confirm-name 'Key requirements'"]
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

        /// The exact observed widget name.
        #[arg(long)]
        confirm_name: Option<String>,
    },

    #[doc = "Built-in agent skills: usage guides for driving this CLI.\nServed by the binary itself, so they always match the installed version.\n\nExamples:\n  ado-cli skills list\n  ado-cli skills get core\n  ado-cli skills get core --full\n  ado-cli skills path"]
    Skills {
        #[command(subcommand)]
        command: Option<SkillsCommand>,
    },
}

/// The `skills` subcommands.
#[derive(Subcommand)]
enum SkillsCommand {
    #[doc = "List built-in skills."]
    List,

    #[doc = "Print a skill's markdown."]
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

    #[doc = "Show where the skill catalog came from."]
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

fn is_dashboard_command(command: &Command) -> bool {
    matches!(
        command,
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
    )
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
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

    let dashboard_command = is_dashboard_command(&cli.command);
    let config = match Config::load_with_overrides(cli.token.as_deref(), cli.base_url.as_deref()) {
        Ok(config) => config,
        Err(error) if dashboard_command => CommandError::new(
            "configuration_error",
            error.to_string(),
            "Check the endpoint, token and optional CA settings, then retry.".to_string(),
        )
        .report(cli.json),
        Err(error) => return Err(error.into()),
    };
    let modules = match create_modules(&config) {
        Ok(modules) => modules,
        Err(error) if dashboard_command => CommandError::new(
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
