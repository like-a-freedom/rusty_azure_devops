use schemars::schema_for;
use serde_json::{Value, json};

use rusty_azure_devops::domain::pull_request::{
    AbandonPullRequestParams, AddPullRequestReviewerParams, AutoCompleteState, Branch, Change,
    Checks, CommentAck, Commit, CompletePullRequestParams, CompletionReceipt,
    CreatePullRequestParams, CreatePullRequestThreadParams, DeletePullRequestCommentParams,
    FileDiff, GetPullRequestChecksParams, GetPullRequestDiffParams, GetPullRequestParams,
    GetPullRequestThreadParams, Iteration, LinkPullRequestWorkItemParams, ListBranchesParams,
    ListPullRequestChangesParams, ListPullRequestCommitsParams, ListPullRequestIterationsParams,
    ListPullRequestReviewersParams, ListPullRequestThreadsParams, ListPullRequestWorkItemsParams,
    ListPullRequestsParams, ListRepositoriesParams, Page, PullRequest, PullRequestSummary,
    PullRequestToolResult, ReactivatePullRequestParams, RelationState,
    RemovePullRequestReviewerParams, ReplyPullRequestCommentParams, Repository, ReviewComment,
    Reviewer, ReviewerAck, SetPullRequestAutoCompleteParams, SetPullRequestDraftParams, Thread,
    UnlinkPullRequestWorkItemParams, UpdatePullRequestCommentParams, UpdatePullRequestParams,
    UpdatePullRequestThreadParams, VotePullRequestParams, VoteReceipt, WorkItemRef,
};
use rusty_azure_devops::{
    AddDashboardWidgetParams, AddDashboardWidgetResult, CreateDashboardParams,
    CreateDashboardResult, CreateWorkItemParams, CreateWorkItemResult, DashboardToolResult,
    DeleteDashboardParams, DeleteDashboardResult, DeleteDashboardWidgetParams,
    DeleteDashboardWidgetResult, GetDashboardParams, GetDashboardResult, GetDashboardWidgetParams,
    GetDashboardWidgetResult, GetWorkItemResult, ListDashboardWidgetTypesParams,
    ListDashboardWidgetTypesResult, ListDashboardsParams, ListDashboardsResult, ListProjectsResult,
    ListTeamsParams, ListTeamsResult, SearchWorkItemsResult, StatusResult, UpdateDashboardParams,
    UpdateDashboardResult, UpdateDashboardWidgetParams, UpdateDashboardWidgetResult,
};

fn root_schema<T: schemars::JsonSchema>() -> Value {
    let s = schema_for!(T);
    serde_json::to_value(&s).expect("serialize schema")
}

fn tool_input_schema<T: schemars::JsonSchema + std::any::Any>() -> Value {
    let schema = rmcp::handler::server::tool::schema_for_input::<T>()
        .expect("RMCP input schema must be an object");
    Value::Object(schema.as_ref().clone())
}

fn tool_output_schema<T: schemars::JsonSchema + std::any::Any>() -> Value {
    let schema = rmcp::handler::server::tool::schema_for_output::<T>();
    Value::Object(schema.as_ref().clone())
}

fn assert_root_is_object(v: &Value) {
    let t = v
        .get("schema")
        .and_then(|s| s.get("type"))
        .or_else(|| v.get("type"));
    let got = if let Some(tt) = t {
        tt.clone()
    } else if v.get("properties").is_some() {
        Value::String("object".into())
    } else {
        panic!("schema root missing type and properties: {}", v);
    };
    if got == Value::String("object".into()) {
        return;
    }
    if got
        == Value::Array(vec![
            Value::String("object".into()),
            Value::String("null".into()),
        ])
    {
        return;
    }
    panic!("root is not object: {}", v);
}

fn assert_array_items_are_object(schema: &Value, prop: &str) {
    let props = schema
        .get("schema")
        .and_then(|s| s.get("properties"))
        .or_else(|| schema.get("properties"))
        .expect("properties missing");
    let p = props
        .get(prop)
        .unwrap_or_else(|| panic!("property {} missing", prop));
    let items = p
        .get("items")
        .unwrap_or_else(|| panic!("array property {} missing items", prop));
    if items.get("type").is_some() {
        let ty = items.get("type").unwrap();
        assert!(
            ty == "object"
                || (ty.is_array() && ty.as_array().unwrap().iter().any(|x| x == "object")),
            "items type not object: {}",
            items
        );
        return;
    }
    if items.get("$ref").is_some() {
        let r = items.get("$ref").unwrap().as_str().unwrap();
        let def_name = r.trim_start_matches("#/$defs/");
        let defs = schema
            .get("schema")
            .and_then(|s| s.get("$defs"))
            .or_else(|| schema.get("$defs"))
            .expect("$defs missing");
        let def = defs
            .get(def_name)
            .unwrap_or_else(|| panic!("def {} missing", def_name));
        let ty = def.get("type").expect("def type missing");
        assert!(
            ty == "object"
                || (ty.is_array() && ty.as_array().unwrap().iter().any(|x| x == "object")),
            "def {} is not object: {}",
            def_name,
            def
        );
        return;
    }
    if items.get("additionalProperties").is_some() {
        return;
    }
    panic!("array items schema is not object or $ref or map: {}", items);
}

#[test]
fn validate_all_tool_schemas() {
    let schemas = vec![
        (
            "CreateWorkItemResult",
            root_schema::<CreateWorkItemResult>(),
        ),
        ("GetWorkItemResult", root_schema::<GetWorkItemResult>()),
        ("ListProjectsResult", root_schema::<ListProjectsResult>()),
        ("StatusResult", root_schema::<StatusResult>()),
        (
            "SearchWorkItemsResult",
            root_schema::<SearchWorkItemsResult>(),
        ),
    ];
    for (_name, s) in schemas {
        assert_root_is_object(&s);
    }

    let create_schema = root_schema::<CreateWorkItemParams>();
    assert_array_items_are_object(&create_schema, "relations");

    let search_schema = root_schema::<SearchWorkItemsResult>();
    let props = search_schema
        .get("schema")
        .and_then(|s| s.get("properties"))
        .or_else(|| search_schema.get("properties"))
        .expect("properties missing");
    let ids = props.get("ids").expect("ids missing");
    let id_items = ids.get("items").expect("ids items missing");
    assert_eq!(id_items.get("type").unwrap(), "integer");

    assert!(props.get("details").is_some());
    assert_array_items_are_object(&search_schema, "details");

    let list_schema = root_schema::<ListProjectsResult>();
    assert_array_items_are_object(&list_schema, "projects");

    let status_schema = root_schema::<StatusResult>();
    assert_array_items_are_object(&status_schema, "projects");
}

/// Parity test: every CLI subcommand must map to a `Tool` variant.
/// CLI `Command` is private to the binary, so we assert against the known
/// list of CLI subcommand names. If a new CLI command is added without a
/// corresponding `Tool`, this test will fail.
///
/// (CLI subcommand name, expected Tool variant).
/// Keep this list in sync with the `Command` enum in bin/cli.rs.
/// login/logout/skills are CLI-only (like `gcx login`, `pangolin
/// login/logout`, `keenable login/logout`) and intentionally absent here:
/// local secret ops and the bundled skill catalog must not become MCP
/// tools.
const CLI_TO_TOOL: &[(&str, &str)] = &[
    ("status", "get_status"),
    ("list-projects", "list_projects"),
    ("get-work-item", "get_work_item"),
    ("create-work-item", "create_work_item"),
    ("update-work-item", "update_work_item"),
    ("manage-link", "manage_work_item_link"),
    ("search", "search_work_items"),
    ("comments", "get_workitem_comments"),
    ("add-comment", "add_comment"),
    ("get-query-results", "get_query_results"),
    ("list-teams", "list_teams"),
    ("list-dashboards", "list_dashboards"),
    ("get-dashboard", "get_dashboard"),
    ("create-dashboard", "create_dashboard"),
    ("update-dashboard", "update_dashboard"),
    ("delete-dashboard", "delete_dashboard"),
    ("list-dashboard-widget-types", "list_dashboard_widget_types"),
    ("get-dashboard-widget", "get_dashboard_widget"),
    ("add-dashboard-widget", "add_dashboard_widget"),
    ("update-dashboard-widget", "update_dashboard_widget"),
    ("delete-dashboard-widget", "delete_dashboard_widget"),
    ("list-repositories", "list_repositories"),
    ("list-branches", "list_branches"),
    ("list-pull-requests", "list_pull_requests"),
    ("get-pull-request", "get_pull_request"),
    ("create-pull-request", "create_pull_request"),
    ("update-pull-request", "update_pull_request"),
    ("abandon-pull-request", "abandon_pull_request"),
    ("reactivate-pull-request", "reactivate_pull_request"),
    ("list-pull-request-threads", "list_pull_request_threads"),
    ("get-pull-request-thread", "get_pull_request_thread"),
    ("create-pull-request-thread", "create_pull_request_thread"),
    ("reply-pull-request-comment", "reply_pull_request_comment"),
    ("update-pull-request-comment", "update_pull_request_comment"),
    ("delete-pull-request-comment", "delete_pull_request_comment"),
    ("update-pull-request-thread", "update_pull_request_thread"),
    ("list-pull-request-commits", "list_pull_request_commits"),
    (
        "list-pull-request-iterations",
        "list_pull_request_iterations",
    ),
    ("list-pull-request-changes", "list_pull_request_changes"),
    ("get-pull-request-diff", "get_pull_request_diff"),
    ("list-pull-request-reviewers", "list_pull_request_reviewers"),
    ("add-pull-request-reviewer", "add_pull_request_reviewer"),
    (
        "remove-pull-request-reviewer",
        "remove_pull_request_reviewer",
    ),
    ("vote-pull-request", "vote_pull_request"),
    (
        "list-pull-request-work-items",
        "list_pull_request_work_items",
    ),
    ("link-pull-request-work-item", "link_pull_request_work_item"),
    (
        "unlink-pull-request-work-item",
        "unlink_pull_request_work_item",
    ),
    ("get-pull-request-checks", "get_pull_request_checks"),
    ("set-pull-request-draft", "set_pull_request_draft"),
    (
        "set-pull-request-auto-complete",
        "set_pull_request_auto_complete",
    ),
    ("complete-pull-request", "complete_pull_request"),
];

/// CLI-only commands with no MCP tool mirror. If a Tool variant ever
/// appears for one of these, this fails loudly: local secret ops and the
/// bundled skill catalog must stay out of the MCP surface.
const CLI_ONLY: &[&str] = &["login", "logout", "skills"];

#[test]
fn tool_enum_covers_all_cli_commands() {
    use rusty_azure_devops::tools::Tool;

    let tool_names: Vec<&str> = Tool::ALL.iter().map(|t| t.as_str()).collect();
    for (cli_cmd, expected_tool) in CLI_TO_TOOL {
        assert!(
            tool_names.contains(expected_tool),
            "CLI command '{}' expects tool '{}' which does not exist in Tool enum. Available: {:?}",
            cli_cmd,
            expected_tool,
            tool_names,
        );
    }

    for cli_cmd in CLI_ONLY {
        assert!(
            !tool_names.contains(cli_cmd),
            "CLI-only '{}' must not gain an MCP tool (local secret op)",
            cli_cmd,
        );
    }
}

/// Extract command names from the skill reference.
///
/// A command counts as documented only when a line, after leading
/// whitespace is stripped, begins with `ado-cli `. The anchor is what makes
/// the rule work: an unanchored scan would match ordinary prose.
fn documented_commands(reference: &str) -> Vec<String> {
    let mut names: Vec<String> = reference
        .lines()
        .map(str::trim_start)
        .filter_map(|line| line.strip_prefix("ado-cli "))
        .filter_map(|rest| rest.split_whitespace().next())
        .filter(|word| {
            !word.is_empty()
                && word.starts_with(|c: char| c.is_ascii_lowercase())
                && word
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn skill_documents_every_cli_command_and_no_other() {
    let catalog = rusty_azure_devops::skills::embedded_catalog().expect("embedded catalog");
    let core = catalog.get("core").expect("core skill");
    let reference = core
        .files
        .iter()
        .find(|f| f.path == "references/commands.md")
        .expect("commands.md is a core reference")
        .content
        .clone();

    let documented = documented_commands(&reference);

    let mut expected: Vec<String> = CLI_TO_TOOL
        .iter()
        .map(|(cli, _)| (*cli).to_string())
        .collect();
    expected.extend(CLI_ONLY.iter().map(|s| (*s).to_string()));
    expected.sort();
    expected.dedup();

    for name in &expected {
        assert!(
            documented.contains(name),
            "the skill must document `ado-cli {name}`; documented: {documented:?}"
        );
    }

    // clap synthesizes `help`; it is a real command but not one of ours.
    let allowed: Vec<String> = expected
        .iter()
        .cloned()
        .chain(["help".to_string()])
        .collect();
    for name in &documented {
        assert!(
            allowed.contains(name),
            "the skill documents `ado-cli {name}`, which is not a CLI command"
        );
    }
}

// ---------------------------------------------------------------------------
// Dashboard surfaces
// ---------------------------------------------------------------------------

/// The eleven dashboard tools with their published input and result schemas.
///
/// The result schema is generated from the envelope type, which is the same
/// type the server serializes for a success and for a refusal. That is why one
/// schema covers both branches.
fn dashboard_schemas() -> Vec<(&'static str, Value, Value)> {
    vec![
        (
            "list_teams",
            tool_input_schema::<ListTeamsParams>(),
            tool_output_schema::<DashboardToolResult<ListTeamsResult>>(),
        ),
        (
            "list_dashboards",
            tool_input_schema::<ListDashboardsParams>(),
            tool_output_schema::<DashboardToolResult<ListDashboardsResult>>(),
        ),
        (
            "get_dashboard",
            tool_input_schema::<GetDashboardParams>(),
            tool_output_schema::<DashboardToolResult<GetDashboardResult>>(),
        ),
        (
            "create_dashboard",
            tool_input_schema::<CreateDashboardParams>(),
            tool_output_schema::<DashboardToolResult<CreateDashboardResult>>(),
        ),
        (
            "update_dashboard",
            tool_input_schema::<UpdateDashboardParams>(),
            tool_output_schema::<DashboardToolResult<UpdateDashboardResult>>(),
        ),
        (
            "delete_dashboard",
            tool_input_schema::<DeleteDashboardParams>(),
            tool_output_schema::<DashboardToolResult<DeleteDashboardResult>>(),
        ),
        (
            "list_dashboard_widget_types",
            tool_input_schema::<ListDashboardWidgetTypesParams>(),
            tool_output_schema::<DashboardToolResult<ListDashboardWidgetTypesResult>>(),
        ),
        (
            "get_dashboard_widget",
            tool_input_schema::<GetDashboardWidgetParams>(),
            tool_output_schema::<DashboardToolResult<GetDashboardWidgetResult>>(),
        ),
        (
            "add_dashboard_widget",
            tool_input_schema::<AddDashboardWidgetParams>(),
            tool_output_schema::<DashboardToolResult<AddDashboardWidgetResult>>(),
        ),
        (
            "update_dashboard_widget",
            tool_input_schema::<UpdateDashboardWidgetParams>(),
            tool_output_schema::<DashboardToolResult<UpdateDashboardWidgetResult>>(),
        ),
        (
            "delete_dashboard_widget",
            tool_input_schema::<DeleteDashboardWidgetParams>(),
            tool_output_schema::<DashboardToolResult<DeleteDashboardWidgetResult>>(),
        ),
    ]
}

fn dashboard_result_data_examples() -> Vec<(&'static str, Value)> {
    let scope = json!({
        "kind":"project",
        "project_id":"10000000-0000-4000-8000-000000000001"
    });
    let dashboard_id = "10000000-0000-4000-8000-000000000002";
    let widget_id = "10000000-0000-4000-8000-000000000003";
    let dashboard = json!({
        "scope":scope,
        "dashboard_id":dashboard_id,
        "name":"Release"
    });
    let widget = json!({
        "scope":scope,
        "dashboard_id":dashboard_id,
        "widget_id":widget_id,
        "name":"Query"
    });
    let empty_page = json!({
        "items":[],
        "offset":0,
        "limit":25,
        "next_offset":null
    });
    let project = json!({"id":"10000000-0000-4000-8000-000000000001","name":"Delivery"});

    vec![
        ("list_teams", json!({"project":project,"teams":empty_page})),
        (
            "list_dashboards",
            json!({"project":project,"dashboards":empty_page}),
        ),
        (
            "get_dashboard",
            json!({"dashboard":dashboard,"widgets":empty_page}),
        ),
        ("create_dashboard", json!({"dashboard":dashboard})),
        (
            "update_dashboard",
            json!({"dashboard":dashboard,"changed":true}),
        ),
        (
            "delete_dashboard",
            json!({
                "dashboard":{"scope":scope,"dashboard_id":dashboard_id},
                "name":"Release",
                "observed_widget_count":0,
                "deleted":true
            }),
        ),
        (
            "list_dashboard_widget_types",
            json!({"project_id":"10000000-0000-4000-8000-000000000001","widget_types":empty_page}),
        ),
        ("get_dashboard_widget", json!({"widget":widget})),
        ("add_dashboard_widget", json!({"widget":widget})),
        (
            "update_dashboard_widget",
            json!({"widget":widget,"changed":true}),
        ),
        (
            "delete_dashboard_widget",
            json!({
                "widget":{"scope":scope,"dashboard_id":dashboard_id,"widget_id":widget_id},
                "name":"Query",
                "deleted":true
            }),
        ),
    ]
}

fn properties(schema: &Value) -> &Value {
    schema
        .get("properties")
        .or_else(|| schema.get("schema").and_then(|s| s.get("properties")))
        .expect("properties")
}

/// Both branches of the dashboard envelope are one object schema.
#[test]
fn dashboard_schemas_have_an_object_root_and_an_ok_discriminator() {
    let result_examples = dashboard_result_data_examples();
    for (tool, input, output) in dashboard_schemas() {
        assert_root_is_object(&input);
        assert_root_is_object(&output);
        let props = properties(&output);
        assert!(
            props.get("ok").is_some(),
            "{tool}: the result schema must publish the ok discriminator: {output}"
        );
        assert!(
            props.get("reason").is_some(),
            "{tool}: the result schema must publish the failure reason: {output}"
        );
        assert!(
            props.get("data").is_some(),
            "{tool}: the result schema must publish the success data: {output}"
        );
        let success = json!({"ok":true,"data":result_examples.iter().find(|(name, _)| *name == tool).expect("data example").1});
        let refusal = json!({
            "ok":false,
            "reason":"invalid_input",
            "detail":"invalid input",
            "hint":"Correct the named field or flag and retry."
        });
        assert!(
            jsonschema::is_valid(&output, &success),
            "{tool}: representative serialized success must validate: {success}"
        );
        assert!(
            jsonschema::is_valid(&output, &refusal),
            "{tool}: representative serialized refusal must validate: {refusal}"
        );
        for invalid in [
            json!({"ok": true}),
            json!({"ok": false}),
            json!({"ok": true, "data": null}),
            json!({"ok": false, "reason": "invalid_input", "detail": "invalid input"}),
            json!({"ok": false, "reason": null, "detail": "invalid input", "hint": "Retry"}),
            json!({"ok": true, "data": success["data"], "reason": "invalid_input"}),
            json!({"ok": false, "data": success["data"], "reason": refusal["reason"], "detail": refusal["detail"], "hint": refusal["hint"]}),
        ] {
            assert!(
                !jsonschema::is_valid(&output, &invalid),
                "{tool}: {invalid} must not validate"
            );
        }
    }
}

#[test]
fn widget_inputs_publish_only_supported_configuration_modes() {
    let add = root_schema::<AddDashboardWidgetParams>();
    let update = root_schema::<UpdateDashboardWidgetParams>();
    for (tool, schema) in [
        ("add_dashboard_widget", add),
        ("update_dashboard_widget", update),
    ] {
        let rendered = schema.to_string();
        assert!(
            !rendered.contains("query_tile") && !rendered.contains("query_id"),
            "{tool} must not advertise an unverified Query Tile workflow: {rendered}"
        );
    }
}

#[test]
fn tool_input_schemas_publish_runtime_string_and_paging_bounds() {
    let list = root_schema::<ListDashboardsParams>();
    let list_properties = properties(&list);
    assert_eq!(list_properties["offset"]["maximum"], 1_000_000);
    assert_eq!(list_properties["limit"]["minimum"], 1);
    assert_eq!(list_properties["limit"]["maximum"], 100);

    let create = root_schema::<CreateDashboardParams>();
    assert_eq!(properties(&create)["name"]["minLength"], 1);
    assert_eq!(properties(&create)["name"]["maxLength"], 128);
    assert_eq!(properties(&create)["description"]["maxLength"], 1024);

    let update = root_schema::<UpdateDashboardWidgetParams>();
    let update_with_version = json!({
        "scope":{"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
        "dashboard_id":"10000000-0000-4000-8000-000000000002",
        "widget_id":"10000000-0000-4000-8000-000000000003",
        "expected_revision":"3",
        "changes":{"configuration":{"mode":"opaque","settings":"{}","settings_version":{"major":1,"minor":0,"patch":0}}}
    });
    assert!(jsonschema::is_valid(&update, &update_with_version));
    let mut invalid_negative_version = update_with_version.clone();
    invalid_negative_version["changes"]["configuration"]["settings_version"]["major"] = json!(-1);
    assert!(!jsonschema::is_valid(&update, &invalid_negative_version));
    let mut invalid_large_version = update_with_version;
    invalid_large_version["changes"]["configuration"]["settings_version"]["major"] =
        json!(2_147_483_648_i64);
    assert!(!jsonschema::is_valid(&update, &invalid_large_version));
}

#[test]
fn widget_settings_update_schema_enforces_the_runtime_byte_limit() {
    let schema = tool_input_schema::<UpdateDashboardWidgetParams>();
    let mut input = json!({
        "scope":{"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
        "dashboard_id":"10000000-0000-4000-8000-000000000002",
        "widget_id":"10000000-0000-4000-8000-000000000003",
        "expected_revision":"3",
        "changes":{"configuration":{"mode":"opaque","settings":""}}
    });
    input["changes"]["configuration"]["settings"] = Value::String("x".repeat(65_536));
    assert!(jsonschema::is_valid(&schema, &input));

    input["changes"]["configuration"]["settings"] = Value::String("x".repeat(65_537));
    assert!(
        !jsonschema::is_valid(&schema, &input),
        "the advertised update payload limit must match validate_settings"
    );
}

#[test]
fn tool_input_schemas_reject_null_and_empty_changes() {
    let teams = root_schema::<ListTeamsParams>();
    assert!(
        !jsonschema::is_valid(&teams, &json!({"project":"Delivery","offset":null})),
        "an omitted paging value is valid, an explicit null is not"
    );

    let dashboard_update = root_schema::<UpdateDashboardParams>();
    assert!(
        !jsonschema::is_valid(
            &dashboard_update,
            &json!({
                "scope":{"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
                "dashboard_id":"10000000-0000-4000-8000-000000000002",
                "expected_revision":"7",
                "changes":{}
            })
        ),
        "an empty metadata patch is refused at runtime and must be excluded by schema"
    );
    let mut unknown_change = json!({
        "scope":{"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
        "dashboard_id":"10000000-0000-4000-8000-000000000002",
        "expected_revision":"7",
        "changes":{"name":"Release","unknown":true}
    });
    assert!(!jsonschema::is_valid(&dashboard_update, &unknown_change));
    unknown_change["changes"] = json!({"name":"Release"});
    assert!(jsonschema::is_valid(&dashboard_update, &unknown_change));

    let get_dashboard = root_schema::<GetDashboardParams>();
    assert!(!jsonschema::is_valid(
        &get_dashboard,
        &json!({
            "scope":{"kind":"project","project_id":"10000000-0000-4000-8000-000000000001","ignored":true},
            "dashboard_id":"10000000-0000-4000-8000-000000000002"
        })
    ));

    let mut offset_overflow = json!({"project":"Delivery","offset":1_000_001});
    assert!(!jsonschema::is_valid(
        &root_schema::<ListTeamsParams>(),
        &offset_overflow
    ));
    offset_overflow["offset"] = json!(1_000_000);
    assert!(jsonschema::is_valid(
        &root_schema::<ListTeamsParams>(),
        &offset_overflow
    ));
    assert!(!jsonschema::is_valid(
        &root_schema::<CreateDashboardParams>(),
        &json!({
            "scope":{"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
            "name":""
        })
    ));

    let list_dashboards = root_schema::<ListDashboardsParams>();
    assert!(jsonschema::is_valid(
        &list_dashboards,
        &json!({"project":"Delivery", "team_id":"10000000-0000-4000-8000-000000000004", "scope_kind":"team"})
    ));
    assert!(
        !jsonschema::is_valid(
            &list_dashboards,
            &json!({"project":"Delivery", "team_id":"10000000-0000-4000-8000-000000000004"})
        ),
        "a team_id requires scope_kind=team"
    );
    assert!(
        !jsonschema::is_valid(
            &list_dashboards,
            &json!({"project":"Delivery", "team_id":"10000000-0000-4000-8000-000000000004", "scope_kind":"project"})
        ),
        "team_id cannot be used with project scope"
    );

    let widget_add = root_schema::<AddDashboardWidgetParams>();
    let widget_add_base = json!({
        "scope":{"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
        "dashboard_id":"10000000-0000-4000-8000-000000000002",
        "contribution_id":"ms.example.Tile",
        "name":"Query",
        "position":{"row":0,"column":0},
        "size":{"rows":1,"columns":1}
    });
    let mut add_opaque = widget_add_base.clone();
    add_opaque["configuration"] = json!({"mode":"opaque"});
    assert!(
        !jsonschema::is_valid(&widget_add, &add_opaque),
        "adding an opaque configuration requires settings"
    );
    let mut add_null_settings = widget_add_base.clone();
    add_null_settings["configuration"] = json!({"mode":"opaque","settings":null});
    assert!(
        !jsonschema::is_valid(&widget_add, &add_null_settings),
        "adding settings must use a string payload"
    );

    let widget_update = root_schema::<UpdateDashboardWidgetParams>();
    let widget_update_base = json!({
        "scope":{"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
        "dashboard_id":"10000000-0000-4000-8000-000000000002",
        "widget_id":"10000000-0000-4000-8000-000000000003",
        "expected_revision":"3",
        "changes":{"configuration":{"mode":"opaque","settings":"{}"}}
    });
    assert!(jsonschema::is_valid(&widget_update, &widget_update_base));
    let mut update_default = widget_update_base.clone();
    update_default["changes"]["configuration"] = json!({"mode":"default"});
    assert!(
        !jsonschema::is_valid(&widget_update, &update_default),
        "existing widget configuration cannot be reset to defaults"
    );
    let mut update_missing_settings = widget_update_base.clone();
    update_missing_settings["changes"]["configuration"] = json!({"mode":"opaque"});
    assert!(
        !jsonschema::is_valid(&widget_update, &update_missing_settings),
        "an opaque update requires an explicit settings value or clear request"
    );
    let mut update_clear_settings = widget_update_base;
    update_clear_settings["changes"]["configuration"]["settings"] = Value::Null;
    assert!(
        jsonschema::is_valid(&widget_update, &update_clear_settings),
        "the clear request is valid input and returns a classified unsupported-configuration result"
    );
}

#[test]
fn dashboard_optional_inputs_are_omittable_but_not_null() {
    let project_scope = json!({
        "kind":"project",
        "project_id":"10000000-0000-4000-8000-000000000001"
    });
    let cases = vec![
        (
            "list_teams",
            root_schema::<ListTeamsParams>(),
            json!({"project":"Delivery"}),
            vec!["/offset", "/limit"],
        ),
        (
            "list_dashboards",
            root_schema::<ListDashboardsParams>(),
            json!({"project":"Delivery"}),
            vec![
                "/scope_kind",
                "/team_id",
                "/name_contains",
                "/offset",
                "/limit",
            ],
        ),
        (
            "get_dashboard",
            root_schema::<GetDashboardParams>(),
            json!({"scope":project_scope,"dashboard_id":"10000000-0000-4000-8000-000000000002"}),
            vec!["/offset", "/limit"],
        ),
        (
            "list_dashboard_widget_types",
            root_schema::<ListDashboardWidgetTypesParams>(),
            json!({"project_id":"10000000-0000-4000-8000-000000000001"}),
            vec!["/search", "/include_unavailable", "/offset", "/limit"],
        ),
        (
            "create_dashboard",
            root_schema::<CreateDashboardParams>(),
            json!({"scope":project_scope,"name":"Release"}),
            vec!["/description", "/refresh_enabled"],
        ),
        (
            "update_dashboard",
            root_schema::<UpdateDashboardParams>(),
            json!({
                "scope":project_scope,
                "dashboard_id":"10000000-0000-4000-8000-000000000002",
                "expected_revision":"7",
                "changes":{"name":"Release overview"}
            }),
            vec![
                "/changes/name",
                "/changes/description",
                "/changes/refresh_enabled",
            ],
        ),
        (
            "add_dashboard_widget",
            root_schema::<AddDashboardWidgetParams>(),
            json!({
                "scope":project_scope,
                "dashboard_id":"10000000-0000-4000-8000-000000000002",
                "contribution_id":"ms.example.Tile",
                "name":"Query",
                "position":{"row":0,"column":0},
                "size":{"rows":1,"columns":1}
            }),
            vec!["/configuration"],
        ),
        (
            "update_dashboard_widget",
            root_schema::<UpdateDashboardWidgetParams>(),
            json!({
                "scope":project_scope,
                "dashboard_id":"10000000-0000-4000-8000-000000000002",
                "widget_id":"10000000-0000-4000-8000-000000000003",
                "expected_revision":"3",
                "changes":{"name":"Query"}
            }),
            vec![
                "/changes/name",
                "/changes/position",
                "/changes/size",
                "/changes/configuration",
            ],
        ),
        (
            "get_dashboard_widget",
            root_schema::<GetDashboardWidgetParams>(),
            json!({
                "scope":project_scope,
                "dashboard_id":"10000000-0000-4000-8000-000000000002",
                "widget_id":"10000000-0000-4000-8000-000000000003"
            }),
            vec!["/include_settings"],
        ),
    ];

    for (tool, schema, base, optional_paths) in cases {
        assert!(
            jsonschema::is_valid(&schema, &base),
            "{tool}: omitted optionals must be valid"
        );
        for path in optional_paths {
            let pointer = path.to_string();
            let mut explicit_null = base.clone();
            let segments: Vec<_> = pointer.trim_start_matches('/').split('/').collect();
            let (field, parents) = segments
                .split_last()
                .unwrap_or_else(|| panic!("{tool}: empty schema-test path"));
            let mut parent = &mut explicit_null;
            for segment in parents {
                parent = parent
                    .as_object_mut()
                    .unwrap_or_else(|| panic!("{tool}: parent for {pointer} must be an object"))
                    .entry((*segment).to_string())
                    .or_insert_with(|| Value::Object(serde_json::Map::new()));
            }
            parent
                .as_object_mut()
                .unwrap_or_else(|| panic!("{tool}: parent for {pointer} must be an object"))
                .insert((*field).to_string(), Value::Null);
            assert!(
                !jsonschema::is_valid(&schema, &explicit_null),
                "{tool}: {pointer} must be omitted instead of null"
            );
        }
    }

    let mut add_version_null = json!({
        "scope":project_scope,
        "dashboard_id":"10000000-0000-4000-8000-000000000002",
        "contribution_id":"ms.example.Tile",
        "name":"Query",
        "position":{"row":0,"column":0},
        "size":{"rows":1,"columns":1},
        "configuration":{"mode":"opaque","settings":"{}","settings_version":null}
    });
    let add_schema = root_schema::<AddDashboardWidgetParams>();
    assert!(!jsonschema::is_valid(&add_schema, &add_version_null));
    add_version_null["configuration"]["settings_version"] = json!({
        "major":1,"minor":0,"patch":0
    });
    assert!(jsonschema::is_valid(&add_schema, &add_version_null));
}

/// Regenerate with REGEN_SCHEMAS=1 cargo gc test -p rusty_azure_devops --test schema_validation.
#[test]
fn work_item_schemas_match_the_published_contract() {
    use rusty_azure_devops::domain::*;
    fn pair<I: schemars::JsonSchema + 'static, O: schemars::JsonSchema + 'static>(
        name: &'static str,
    ) -> (&'static str, Value, Value) {
        (
            name,
            tool_input_schema::<I>(),
            tool_output_schema::<rusty_azure_devops::tools::WorkItemToolResult<O>>(),
        )
    }
    check_published_schemas([
        pair::<GetStatusParams, StatusResult>("get_status"),
        pair::<ListProjectsParams, ListProjectsResult>("list_projects"),
        pair::<GetWorkItemParams, GetWorkItemResult>("get_work_item"),
        pair::<CreateWorkItemParams, CreateWorkItemResult>("create_work_item"),
        pair::<UpdateWorkItemParams, GetWorkItemResult>("update_work_item"),
        pair::<ManageWorkItemLinkParams, ManageWorkItemLinkResult>("manage_work_item_link"),
        pair::<SearchWorkItemsParams, SearchWorkItemsResult>("search_work_items"),
        pair::<GetWorkitemCommentsParams, GetWorkitemCommentsResult>("get_workitem_comments"),
        pair::<GetQueryParams, GetQueryResult>("get_query_results"),
        pair::<AddCommentParams, AddCommentResult>("add_comment"),
    ]);
}

#[test]
fn dashboard_schemas_are_published_from_the_same_types() {
    check_published_schemas(dashboard_schemas());
}

fn check_published_schemas(schemas: impl IntoIterator<Item = (&'static str, Value, Value)>) {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/schemas");
    let regenerate = std::env::var_os("REGEN_SCHEMAS").is_some();
    for (tool, input, output) in schemas {
        for (suffix, schema) in [("", &input), ("_result", &output)] {
            // The update result shares the published get_work_item schema.
            if tool == "update_work_item" && suffix == "_result" {
                continue;
            }
            let path = directory.join(format!("{tool}{suffix}.schema.json"));
            if regenerate {
                let rendered = serde_json::to_string_pretty(schema).expect("render schema");
                std::fs::write(&path, format!("{rendered}\n")).expect("write schema");
                continue;
            }
            let raw = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
            let committed: Value = serde_json::from_str(&raw)
                .unwrap_or_else(|error| panic!("parse {}: {error}", path.display()));
            assert_eq!(
                committed["$schema"],
                "https://json-schema.org/draft/2020-12/schema",
                "{}",
                path.display()
            );
            assert_eq!(
                committed,
                *schema,
                "{} is stale; regenerate with REGEN_SCHEMAS=1",
                path.display()
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Pull request surfaces
// ---------------------------------------------------------------------------

/// The pull request tools published so far with their input and result
/// schemas. Extend this list with each increment.
fn pull_request_schemas() -> Vec<(&'static str, Value, Value)> {
    vec![
        (
            "list_repositories",
            tool_input_schema::<ListRepositoriesParams>(),
            tool_output_schema::<PullRequestToolResult<Page<Repository>>>(),
        ),
        (
            "list_branches",
            tool_input_schema::<ListBranchesParams>(),
            tool_output_schema::<PullRequestToolResult<Page<Branch>>>(),
        ),
        (
            "list_pull_requests",
            tool_input_schema::<ListPullRequestsParams>(),
            tool_output_schema::<PullRequestToolResult<Page<PullRequestSummary>>>(),
        ),
        (
            "get_pull_request",
            tool_input_schema::<GetPullRequestParams>(),
            tool_output_schema::<PullRequestToolResult<PullRequest>>(),
        ),
        (
            "create_pull_request",
            tool_input_schema::<CreatePullRequestParams>(),
            tool_output_schema::<PullRequestToolResult<PullRequest>>(),
        ),
        (
            "update_pull_request",
            tool_input_schema::<UpdatePullRequestParams>(),
            tool_output_schema::<PullRequestToolResult<PullRequest>>(),
        ),
        (
            "abandon_pull_request",
            tool_input_schema::<AbandonPullRequestParams>(),
            tool_output_schema::<PullRequestToolResult<PullRequest>>(),
        ),
        (
            "reactivate_pull_request",
            tool_input_schema::<ReactivatePullRequestParams>(),
            tool_output_schema::<PullRequestToolResult<PullRequest>>(),
        ),
        (
            "list_pull_request_threads",
            tool_input_schema::<ListPullRequestThreadsParams>(),
            tool_output_schema::<PullRequestToolResult<Page<Thread>>>(),
        ),
        (
            "get_pull_request_thread",
            tool_input_schema::<GetPullRequestThreadParams>(),
            tool_output_schema::<PullRequestToolResult<Thread>>(),
        ),
        (
            "create_pull_request_thread",
            tool_input_schema::<CreatePullRequestThreadParams>(),
            tool_output_schema::<PullRequestToolResult<Thread>>(),
        ),
        (
            "reply_pull_request_comment",
            tool_input_schema::<ReplyPullRequestCommentParams>(),
            tool_output_schema::<PullRequestToolResult<ReviewComment>>(),
        ),
        (
            "update_pull_request_comment",
            tool_input_schema::<UpdatePullRequestCommentParams>(),
            tool_output_schema::<PullRequestToolResult<ReviewComment>>(),
        ),
        (
            "delete_pull_request_comment",
            tool_input_schema::<DeletePullRequestCommentParams>(),
            tool_output_schema::<PullRequestToolResult<CommentAck>>(),
        ),
        (
            "update_pull_request_thread",
            tool_input_schema::<UpdatePullRequestThreadParams>(),
            tool_output_schema::<PullRequestToolResult<Thread>>(),
        ),
        (
            "list_pull_request_commits",
            tool_input_schema::<ListPullRequestCommitsParams>(),
            tool_output_schema::<PullRequestToolResult<Page<Commit>>>(),
        ),
        (
            "list_pull_request_iterations",
            tool_input_schema::<ListPullRequestIterationsParams>(),
            tool_output_schema::<PullRequestToolResult<Page<Iteration>>>(),
        ),
        (
            "list_pull_request_changes",
            tool_input_schema::<ListPullRequestChangesParams>(),
            tool_output_schema::<PullRequestToolResult<Page<Change>>>(),
        ),
        (
            "get_pull_request_diff",
            tool_input_schema::<GetPullRequestDiffParams>(),
            tool_output_schema::<PullRequestToolResult<FileDiff>>(),
        ),
        (
            "list_pull_request_reviewers",
            tool_input_schema::<ListPullRequestReviewersParams>(),
            tool_output_schema::<PullRequestToolResult<Page<Reviewer>>>(),
        ),
        (
            "add_pull_request_reviewer",
            tool_input_schema::<AddPullRequestReviewerParams>(),
            tool_output_schema::<PullRequestToolResult<Reviewer>>(),
        ),
        (
            "remove_pull_request_reviewer",
            tool_input_schema::<RemovePullRequestReviewerParams>(),
            tool_output_schema::<PullRequestToolResult<ReviewerAck>>(),
        ),
        (
            "vote_pull_request",
            tool_input_schema::<VotePullRequestParams>(),
            tool_output_schema::<PullRequestToolResult<VoteReceipt>>(),
        ),
        (
            "list_pull_request_work_items",
            tool_input_schema::<ListPullRequestWorkItemsParams>(),
            tool_output_schema::<PullRequestToolResult<Page<WorkItemRef>>>(),
        ),
        (
            "link_pull_request_work_item",
            tool_input_schema::<LinkPullRequestWorkItemParams>(),
            tool_output_schema::<PullRequestToolResult<RelationState>>(),
        ),
        (
            "unlink_pull_request_work_item",
            tool_input_schema::<UnlinkPullRequestWorkItemParams>(),
            tool_output_schema::<PullRequestToolResult<RelationState>>(),
        ),
        (
            "get_pull_request_checks",
            tool_input_schema::<GetPullRequestChecksParams>(),
            tool_output_schema::<PullRequestToolResult<Checks>>(),
        ),
        (
            "set_pull_request_draft",
            tool_input_schema::<SetPullRequestDraftParams>(),
            tool_output_schema::<PullRequestToolResult<PullRequest>>(),
        ),
        (
            "set_pull_request_auto_complete",
            tool_input_schema::<SetPullRequestAutoCompleteParams>(),
            tool_output_schema::<PullRequestToolResult<AutoCompleteState>>(),
        ),
        (
            "complete_pull_request",
            tool_input_schema::<CompletePullRequestParams>(),
            tool_output_schema::<PullRequestToolResult<CompletionReceipt>>(),
        ),
    ]
}

fn pull_request_result_data_examples() -> Vec<(&'static str, Value)> {
    let repository_id = "10000000-0000-4000-8000-000000000002";
    let object_id = "0123456789abcdef0123456789abcdef01234567";
    vec![
        (
            "list_repositories",
            json!({
                "items": [{
                    "id": repository_id,
                    "name": "web",
                    "default_branch": "refs/heads/main",
                    "web_url": "https://example.invalid/web"
                }],
                "next_cursor": null
            }),
        ),
        (
            "list_branches",
            json!({
                "items": [{
                    "ref_name": "refs/heads/main",
                    "object_id": object_id
                }],
                "next_cursor": "v1:example"
            }),
        ),
        (
            "list_pull_requests",
            json!({
                "items": [{
                    "pull_request_id": 7,
                    "repository": {"id": repository_id, "name": "web"},
                    "title": "Change",
                    "status": "active",
                    "is_draft": false,
                    "description_preview": "Short",
                    "description_truncated": false
                }],
                "next_cursor": null
            }),
        ),
        (
            "get_pull_request",
            json!({
                "pull_request_id": 7,
                "repository": {"id": repository_id},
                "status": "active",
                "source_commit_id": object_id,
                "reviewers": [{
                    "identity": {"id": "20000000-0000-4000-8000-000000000002"},
                    "vote": 10,
                    "is_required": true
                }]
            }),
        ),
        (
            "create_pull_request",
            json!({
                "pull_request_id": 7,
                "repository": {"id": repository_id},
                "status": "active",
                "source_commit_id": object_id,
                "reviewers": []
            }),
        ),
        (
            "update_pull_request",
            json!({
                "pull_request_id": 7,
                "repository": {"id": repository_id},
                "status": "active",
                "reviewers": []
            }),
        ),
        (
            "abandon_pull_request",
            json!({
                "pull_request_id": 7,
                "repository": {"id": repository_id},
                "status": "abandoned",
                "reviewers": []
            }),
        ),
        (
            "reactivate_pull_request",
            json!({
                "pull_request_id": 7,
                "repository": {"id": repository_id},
                "status": "active",
                "reviewers": []
            }),
        ),
        (
            "list_pull_request_threads",
            json!({
                "items": [{
                    "id": 3,
                    "status": "active",
                    "comments": [{
                        "id": 1,
                        "parent_comment_id": 0,
                        "content": "Looks good"
                    }]
                }],
                "next_cursor": null
            }),
        ),
        (
            "get_pull_request_thread",
            json!({
                "id": 3,
                "status": "fixed",
                "comments": [{
                    "id": 1,
                    "parent_comment_id": 0,
                    "author": {"id": "20000000-0000-4000-8000-000000000002"},
                    "content": "Looks good",
                    "comment_type": "text"
                }]
            }),
        ),
        (
            "create_pull_request_thread",
            json!({
                "id": 3,
                "status": "active",
                "comments": [{
                    "id": 1,
                    "parent_comment_id": 0,
                    "content": "Please add a test"
                }]
            }),
        ),
        (
            "reply_pull_request_comment",
            json!({
                "id": 8,
                "parent_comment_id": 7,
                "author": {"id": "20000000-0000-4000-8000-000000000001"},
                "content": "Thanks",
                "comment_type": "text"
            }),
        ),
        (
            "update_pull_request_comment",
            json!({
                "id": 8,
                "parent_comment_id": 7,
                "content": "Updated",
                "comment_type": "text"
            }),
        ),
        (
            "delete_pull_request_comment",
            json!({
                "thread_id": 9,
                "comment_id": 8,
                "deleted": true,
                "tombstone_retained": true
            }),
        ),
        (
            "update_pull_request_thread",
            json!({
                "id": 9,
                "status": "fixed",
                "comments": [{
                    "id": 1,
                    "parent_comment_id": 0,
                    "content": "Looks good"
                }]
            }),
        ),
        (
            "list_pull_request_commits",
            json!({
                "items": [{
                    "commit_id": object_id,
                    "author": {"name": "Ada", "date": "2026-12-16T10:00:00Z"},
                    "subject": "Add login"
                }],
                "next_cursor": null
            }),
        ),
        (
            "list_pull_request_iterations",
            json!({
                "items": [{
                    "id": 2,
                    "source_commit_id": object_id,
                    "common_commit_id": object_id
                }],
                "next_cursor": null
            }),
        ),
        (
            "list_pull_request_changes",
            json!({
                "items": [{
                    "change_tracking_id": 8,
                    "change_type": "rename",
                    "old_path": "/src/old.cs",
                    "new_path": "/src/new.cs",
                    "is_folder": false
                }],
                "next_cursor": null
            }),
        ),
        (
            "get_pull_request_diff",
            json!({
                "change_tracking_id": 8,
                "change_type": "edit",
                "old_path": "/src/file.rs",
                "new_path": "/src/file.rs",
                "old_commit_id": "1111111111111111111111111111111111111111",
                "new_commit_id": "2222222222222222222222222222222222222222",
                "iteration": 2,
                "compare_to": 0,
                "unified_diff": "--- a/src/file.rs\n+++ b/src/file.rs\n@@ -1 +1 @@\n-old\n+new\n"
            }),
        ),
        (
            "list_pull_request_reviewers",
            json!({
                "items": [{
                    "identity": {
                        "id": "30000000-0000-4000-8000-000000000001",
                        "display_name": "Alice"
                    },
                    "vote": 10,
                    "is_required": false,
                    "voted_for": []
                }],
                "next_cursor": null
            }),
        ),
        (
            "add_pull_request_reviewer",
            json!({
                "identity": {
                    "id": "30000000-0000-4000-8000-000000000001",
                    "display_name": "Alice"
                },
                "vote": 0,
                "is_required": false,
                "voted_for": []
            }),
        ),
        (
            "remove_pull_request_reviewer",
            json!({
                "pull_request_id": 42,
                "reviewer_id": "30000000-0000-4000-8000-000000000001",
                "removed": true
            }),
        ),
        (
            "vote_pull_request",
            json!({
                "pull_request_id": 42,
                "reviewer": {
                    "identity": {
                        "id": "30000000-0000-4000-8000-000000000001",
                        "display_name": "Alice"
                    },
                    "vote": 10,
                    "is_required": false,
                    "voted_for": []
                },
                "expected_source_commit": object_id,
                "observed_source_commit": object_id,
                "head_changed_after_vote": false
            }),
        ),
        (
            "list_pull_request_work_items",
            json!({
                "items": [{
                    "id": 77,
                    "url": "https://example.invalid/wit/workItems/77"
                }],
                "next_cursor": null
            }),
        ),
        (
            "link_pull_request_work_item",
            json!({
                "work_item_id": 77,
                "rev": 6,
                "explicit_relation_present": true,
                "git_associated": true
            }),
        ),
        (
            "unlink_pull_request_work_item",
            json!({
                "work_item_id": 77,
                "rev": 7,
                "explicit_relation_present": false,
                "git_associated": false
            }),
        ),
        (
            "get_pull_request_checks",
            json!({
                "pull_request_id": 42,
                "state": "no_known_blockers",
                "readiness": {
                    "state": "no_known_blockers",
                    "blockers": [],
                    "unknowns": [],
                    "pending": []
                },
                "pr_status": "active",
                "is_draft": false,
                "merge_status": "succeeded",
                "source_commit_id": object_id,
                "target_commit_id": object_id,
                "head_stable": true,
                "latest_iteration_id": 1,
                "excluded_stale_statuses": 0,
                "statuses": [],
                "policy_evaluations": [],
                "source_errors": []
            }),
        ),
        (
            "set_pull_request_draft",
            json!({
                "pull_request_id": 7,
                "repository": {"id": repository_id, "name": "web"},
                "title": "Change",
                "status": "active",
                "is_draft": false,
                "reviewers": []
            }),
        ),
        (
            "set_pull_request_auto_complete",
            json!({
                "pull_request_id": 7,
                "enabled": true,
                "auto_complete_set_by": {
                    "id": "20000000-0000-4000-8000-000000000001",
                    "display_name": "Ada"
                },
                "completion_options": {
                    "merge_strategy": "squash",
                    "delete_source_branch": false,
                    "transition_work_items": false,
                    "bypass_policy": false
                },
                "future_push_note": "Auto-complete stays armed and can merge future pushes to the source branch as soon as all policies pass.",
                "pull_request": {
                    "pull_request_id": 7,
                    "repository": {"id": repository_id, "name": "web"},
                    "title": "Change",
                    "status": "active",
                    "is_draft": false,
                    "reviewers": []
                }
            }),
        ),
        (
            "complete_pull_request",
            json!({
                "pull_request_id": 7,
                "expected_source_commit": object_id,
                "state": "pending",
                "pr_status": "active",
                "merge_status": "queued",
                "note": "Completion was accepted and is merging asynchronously. Reconcile with get_pull_request without polling indefinitely.",
                "pull_request": {
                    "pull_request_id": 7,
                    "repository": {"id": repository_id, "name": "web"},
                    "title": "Change",
                    "status": "active",
                    "is_draft": false,
                    "merge_status": "queued",
                    "reviewers": []
                }
            }),
        ),
    ]
}

#[test]
fn pull_request_schemas_have_an_object_root_and_an_ok_discriminator() {
    let result_examples = pull_request_result_data_examples();
    for (tool, input, output) in pull_request_schemas() {
        assert_root_is_object(&input);
        assert_root_is_object(&output);
        let props = properties(&output);
        assert!(
            props.get("ok").is_some(),
            "{tool}: the result schema must publish the ok discriminator: {output}"
        );
        assert!(
            props.get("reason").is_some(),
            "{tool}: the result schema must publish the failure reason: {output}"
        );
        assert!(
            props.get("data").is_some(),
            "{tool}: the result schema must publish the success data: {output}"
        );
        let is_mutation = matches!(
            tool,
            "create_pull_request"
                | "update_pull_request"
                | "abandon_pull_request"
                | "reactivate_pull_request"
                | "create_pull_request_thread"
                | "reply_pull_request_comment"
                | "update_pull_request_comment"
                | "delete_pull_request_comment"
                | "update_pull_request_thread"
                | "add_pull_request_reviewer"
                | "remove_pull_request_reviewer"
                | "vote_pull_request"
                | "link_pull_request_work_item"
                | "unlink_pull_request_work_item"
        );
        let mut success = json!({
            "ok": true,
            "data": result_examples
                .iter()
                .find(|(name, _)| *name == tool)
                .expect("data example")
                .1
        });
        let mut refusal = json!({
            "ok": false,
            "reason": "invalid_input",
            "detail": "invalid input",
            "hint": "Correct the named field or flag and retry."
        });
        if is_mutation {
            // A mutation carries its outcome on success and on refusal.
            success["write_outcome"] = json!("applied");
            refusal["write_outcome"] = json!("not_applied");
        }
        assert!(
            jsonschema::is_valid(&output, &success),
            "{tool}: representative serialized success must validate: {success}"
        );
        assert!(
            jsonschema::is_valid(&output, &refusal),
            "{tool}: representative serialized refusal must validate: {refusal}"
        );
        for invalid in [
            json!({"ok": true}),
            json!({"ok": false}),
            json!({"ok": true, "data": null}),
            json!({"ok": false, "reason": "invalid_input", "detail": "invalid input"}),
            json!({"ok": false, "reason": null, "detail": "invalid input", "hint": "Retry"}),
            json!({"ok": true, "data": success["data"], "reason": "invalid_input"}),
            json!({
                "ok": false,
                "data": success["data"],
                "reason": refusal["reason"],
                "detail": refusal["detail"],
                "hint": refusal["hint"]
            }),
        ] {
            assert!(
                !jsonschema::is_valid(&output, &invalid),
                "{tool}: {invalid} must not validate"
            );
        }
    }
}

#[test]
fn pull_request_inputs_publish_runtime_bounds_and_required_selectors() {
    let repositories = root_schema::<ListRepositoriesParams>();
    let props = properties(&repositories);
    assert_eq!(props["project"]["minLength"], 1);
    assert_eq!(props["project"]["maxLength"], 128);
    assert_eq!(props["limit"]["minimum"], 1);
    assert_eq!(props["limit"]["maximum"], 100);
    assert_eq!(props["cursor"]["minLength"], 1);
    assert_eq!(props["cursor"]["maxLength"], 2048);
    assert_eq!(repositories["required"], json!(["project"]));
    for valid in [
        json!({"project": "Delivery"}),
        json!({"project": "Delivery", "limit": 1}),
        json!({"project": "Delivery", "limit": 100, "cursor": "v1:abc"}),
    ] {
        assert!(jsonschema::is_valid(&repositories, &valid), "{valid}");
    }
    for invalid in [
        json!({"project": ""}),
        json!({"project": "x".repeat(129)}),
        json!({"project": "Delivery", "limit": 0}),
        json!({"project": "Delivery", "limit": 101}),
        json!({"project": "Delivery", "cursor": ""}),
        json!({"project": "Delivery", "cursor": "x".repeat(2049)}),
        json!({"project": "Delivery", "unknown": true}),
        json!({"limit": 50}),
    ] {
        assert!(!jsonschema::is_valid(&repositories, &invalid), "{invalid}");
    }

    let branches = root_schema::<ListBranchesParams>();
    let props = properties(&branches);
    assert_eq!(props["project"]["minLength"], 1);
    assert_eq!(props["project"]["maxLength"], 128);
    assert_eq!(props["repository"]["minLength"], 1);
    assert_eq!(props["repository"]["maxLength"], 128);
    assert_eq!(props["prefix"]["minLength"], 1);
    assert_eq!(props["prefix"]["maxLength"], 256);
    assert_eq!(props["limit"]["minimum"], 1);
    assert_eq!(props["limit"]["maximum"], 100);
    assert_eq!(props["cursor"]["minLength"], 1);
    assert_eq!(props["cursor"]["maxLength"], 2048);
    assert_eq!(branches["required"], json!(["project", "repository"]));
    for valid in [
        json!({"project": "Delivery", "repository": "web"}),
        json!({"project": "Delivery", "repository": "web", "prefix": "release/"}),
        json!({
            "project": "Delivery",
            "repository": "web",
            "prefix": "feature/",
            "limit": 100,
            "cursor": "v1:abc"
        }),
    ] {
        assert!(jsonschema::is_valid(&branches, &valid), "{valid}");
    }
    for invalid in [
        json!({"project": "Delivery"}),
        json!({"repository": "web"}),
        json!({"project": "", "repository": "web"}),
        json!({"project": "Delivery", "repository": ""}),
        json!({"project": "Delivery", "repository": "x".repeat(129)}),
        json!({"project": "Delivery", "repository": "web", "prefix": ""}),
        json!({
            "project": "Delivery",
            "repository": "web",
            "prefix": "x".repeat(257)
        }),
        json!({"project": "Delivery", "repository": "web", "limit": 0}),
        json!({"project": "Delivery", "repository": "web", "limit": 101}),
        json!({"project": "Delivery", "repository": "web", "cursor": ""}),
        json!({
            "project": "Delivery",
            "repository": "web",
            "cursor": "x".repeat(2049)
        }),
        json!({"project": "Delivery", "repository": "web", "unknown": true}),
    ] {
        assert!(!jsonschema::is_valid(&branches, &invalid), "{invalid}");
    }

    let create = root_schema::<CreatePullRequestParams>();
    let props = properties(&create);
    assert_eq!(props["source"]["minLength"], 1);
    assert_eq!(props["source"]["maxLength"], 256);
    assert_eq!(props["target"]["minLength"], 1);
    assert_eq!(props["target"]["maxLength"], 256);
    assert_eq!(props["title"]["minLength"], 1);
    assert_eq!(props["title"]["maxLength"], 400);
    assert_eq!(props["description"]["maxLength"], 4000);
    assert_eq!(
        create["required"],
        json!(["project", "repository", "source", "target", "title"])
    );
    for valid in [
        json!({
            "project": "Delivery",
            "repository": "web",
            "source": "feature/x",
            "target": "main",
            "title": "Change",
            "description": "Markdown\n",
            "draft": true
        }),
        json!({
            "project": "Delivery",
            "repository": "web",
            "source": "refs/heads/feature/x",
            "target": "refs/heads/main",
            "title": "x".repeat(400),
            "description": "é".repeat(4000)
        }),
    ] {
        assert!(jsonschema::is_valid(&create, &valid), "{valid}");
    }
    for invalid in [
        json!({"project": "Delivery", "repository": "web", "source": "a", "target": "b"}),
        json!({
            "project": "Delivery",
            "repository": "web",
            "source": "a",
            "target": "b",
            "title": ""
        }),
        json!({
            "project": "Delivery",
            "repository": "web",
            "source": "a",
            "target": "b",
            "title": "x".repeat(401)
        }),
        json!({
            "project": "Delivery",
            "repository": "web",
            "source": "a",
            "target": "b",
            "title": "ok",
            "description": "x".repeat(4001)
        }),
        json!({
            "project": "Delivery",
            "repository": "web",
            "source": "a",
            "target": "b",
            "title": "ok",
            "unknown": true
        }),
    ] {
        assert!(!jsonschema::is_valid(&create, &invalid), "{invalid}");
    }

    let update = root_schema::<UpdatePullRequestParams>();
    let props = properties(&update);
    assert_eq!(props["title"]["minLength"], 1);
    assert_eq!(props["title"]["maxLength"], 400);
    assert_eq!(props["description"]["maxLength"], 4000);
    assert_eq!(props["target"]["minLength"], 1);
    assert_eq!(props["target"]["maxLength"], 256);
    assert_eq!(
        update["required"],
        json!(["project", "repository", "pull_request_id"])
    );
    for valid in [
        json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "description": ""
        }),
        json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "title": "x".repeat(400),
            "target": "refs/heads/release/2"
        }),
    ] {
        assert!(jsonschema::is_valid(&update, &valid), "{valid}");
    }
    for invalid in [
        json!({"project": "Delivery", "repository": "web"}),
        json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "title": ""
        }),
        json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "description": "x".repeat(4001)
        }),
        json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "unknown": true
        }),
    ] {
        assert!(!jsonschema::is_valid(&update, &invalid), "{invalid}");
    }

    let abandon = root_schema::<AbandonPullRequestParams>();
    assert_eq!(
        abandon["required"],
        json!(["project", "repository", "pull_request_id"])
    );
    for valid in [
        json!({"project": "Delivery", "repository": "web", "pull_request_id": 42}),
        json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "confirm": true
        }),
    ] {
        assert!(jsonschema::is_valid(&abandon, &valid), "{valid}");
    }
    for invalid in [
        json!({"project": "Delivery", "repository": "web"}),
        json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "unknown": true
        }),
    ] {
        assert!(!jsonschema::is_valid(&abandon, &invalid), "{invalid}");
    }

    let reactivate = root_schema::<ReactivatePullRequestParams>();
    assert_eq!(
        reactivate["required"],
        json!(["project", "repository", "pull_request_id"])
    );
    assert!(!jsonschema::is_valid(
        &reactivate,
        &json!({"project": "Delivery", "repository": "web"})
    ));
    assert!(jsonschema::is_valid(
        &reactivate,
        &json!({"project": "Delivery", "repository": "web", "pull_request_id": 42})
    ));

    let list_threads = root_schema::<ListPullRequestThreadsParams>();
    let props = properties(&list_threads);
    assert_eq!(props["pull_request_id"]["minimum"], 1);
    assert_eq!(props["limit"]["minimum"], 1);
    assert_eq!(props["limit"]["maximum"], 100);
    assert_eq!(props["cursor"]["minLength"], 1);
    assert_eq!(props["cursor"]["maxLength"], 2048);
    assert_eq!(
        list_threads["required"],
        json!(["project", "repository", "pull_request_id"])
    );
    for valid in [
        json!({"project": "Delivery", "repository": "web", "pull_request_id": 42}),
        json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "status": "wontFix",
            "include_deleted": true,
            "limit": 100,
            "cursor": "v1:abc"
        }),
    ] {
        assert!(jsonschema::is_valid(&list_threads, &valid), "{valid}");
    }
    for invalid in [
        json!({"project": "Delivery", "repository": "web"}),
        json!({"project": "Delivery", "repository": "web", "pull_request_id": 0}),
        json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "status": "bogus"
        }),
        json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "limit": 101
        }),
        json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "unknown": true
        }),
    ] {
        assert!(!jsonschema::is_valid(&list_threads, &invalid), "{invalid}");
    }

    let get_thread = root_schema::<GetPullRequestThreadParams>();
    assert_eq!(
        get_thread["required"],
        json!(["project", "repository", "pull_request_id", "thread_id"])
    );
    assert!(!jsonschema::is_valid(
        &get_thread,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "thread_id": 0
        })
    ));
    assert!(jsonschema::is_valid(
        &get_thread,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "thread_id": 9
        })
    ));

    let create_thread = root_schema::<CreatePullRequestThreadParams>();
    assert_eq!(
        create_thread["required"],
        json!(["project", "repository", "pull_request_id", "content"])
    );
    assert_eq!(properties(&create_thread)["content"]["minLength"], 1);
    assert_eq!(properties(&create_thread)["content"]["maxLength"], 10000);
    assert!(!jsonschema::is_valid(
        &create_thread,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "content": ""
        })
    ));
    let valid_anchor = json!({
        "iteration": 2,
        "compare_to": 0,
        "change_tracking_id": 8,
        "path": "/new.rs",
        "side": "right",
        "start_line": 5,
        "start_offset": 1,
        "end_line": 5,
        "end_offset": 10
    });
    assert!(jsonschema::is_valid(
        &create_thread,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "content": "Inline comment",
            "anchor": valid_anchor
        })
    ));
    let mut missing_offset = valid_anchor.clone();
    missing_offset
        .as_object_mut()
        .unwrap()
        .remove("start_offset");
    assert!(!jsonschema::is_valid(
        &create_thread,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "content": "Inline comment",
            "anchor": missing_offset
        })
    ));
    assert!(!jsonschema::is_valid(
        &create_thread,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "content": "Inline comment",
            "anchor": null
        })
    ));

    let reply = root_schema::<ReplyPullRequestCommentParams>();
    let props = properties(&reply);
    assert_eq!(props["parent_comment_id"]["minimum"], 1);
    assert_eq!(props["content"]["minLength"], 1);
    assert_eq!(props["content"]["maxLength"], 10000);
    assert_eq!(
        reply["required"],
        json!([
            "project",
            "repository",
            "pull_request_id",
            "thread_id",
            "parent_comment_id",
            "content"
        ])
    );
    assert!(!jsonschema::is_valid(
        &reply,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "thread_id": 9,
            "parent_comment_id": 0,
            "content": "Thanks"
        })
    ));
    assert!(!jsonschema::is_valid(
        &reply,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "thread_id": 9,
            "parent_comment_id": 7,
            "content": "é".repeat(10_001)
        })
    ));

    let update = root_schema::<UpdatePullRequestCommentParams>();
    assert_eq!(
        update["required"],
        json!([
            "project",
            "repository",
            "pull_request_id",
            "thread_id",
            "comment_id",
            "content"
        ])
    );
    assert_eq!(properties(&update)["comment_id"]["minimum"], 1);
    assert_eq!(properties(&update)["content"]["maxLength"], 10000);

    let delete = root_schema::<DeletePullRequestCommentParams>();
    assert_eq!(
        delete["required"],
        json!([
            "project",
            "repository",
            "pull_request_id",
            "thread_id",
            "comment_id"
        ])
    );
    assert_eq!(properties(&delete)["comment_id"]["minimum"], 1);
    assert!(!jsonschema::is_valid(
        &delete,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "thread_id": 9,
            "comment_id": 0
        })
    ));

    let thread = root_schema::<UpdatePullRequestThreadParams>();
    assert_eq!(
        thread["required"],
        json!([
            "project",
            "repository",
            "pull_request_id",
            "thread_id",
            "status"
        ])
    );
    for status in [
        "active", "fixed", "wontFix", "closed", "byDesign", "pending",
    ] {
        assert!(
            jsonschema::is_valid(
                &thread,
                &json!({
                    "project": "Delivery",
                    "repository": "web",
                    "pull_request_id": 42,
                    "thread_id": 9,
                    "status": status
                })
            ),
            "{status}"
        );
    }
    assert!(!jsonschema::is_valid(
        &thread,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "thread_id": 9,
            "status": "bogus"
        })
    ));

    let commits = root_schema::<ListPullRequestCommitsParams>();
    assert_eq!(
        commits["required"],
        json!(["project", "repository", "pull_request_id"])
    );
    assert_eq!(properties(&commits)["limit"]["minimum"], 1);
    assert_eq!(properties(&commits)["limit"]["maximum"], 100);
    assert_eq!(properties(&commits)["cursor"]["maxLength"], 2048);

    let iterations_schema = root_schema::<ListPullRequestIterationsParams>();
    assert_eq!(
        iterations_schema["required"],
        json!(["project", "repository", "pull_request_id"])
    );
    assert_eq!(properties(&iterations_schema)["limit"]["maximum"], 100);

    let changes = root_schema::<ListPullRequestChangesParams>();
    assert_eq!(
        changes["required"],
        json!(["project", "repository", "pull_request_id", "iteration"])
    );
    assert_eq!(properties(&changes)["iteration"]["minimum"], 1);
    assert_eq!(properties(&changes)["compare_to"]["minimum"], 0);
    assert_eq!(properties(&changes)["limit"]["maximum"], 100);
    assert!(!jsonschema::is_valid(
        &changes,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "iteration": 0
        })
    ));
    assert!(!jsonschema::is_valid(
        &changes,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "iteration": 2,
            "compare_to": -1
        })
    ));

    let diff = root_schema::<GetPullRequestDiffParams>();
    assert_eq!(
        diff["required"],
        json!([
            "project",
            "repository",
            "pull_request_id",
            "iteration",
            "change_tracking_id"
        ])
    );
    assert_eq!(properties(&diff)["iteration"]["minimum"], 1);
    assert_eq!(properties(&diff)["compare_to"]["minimum"], 0);
    assert_eq!(properties(&diff)["change_tracking_id"]["minimum"], 1);
    assert!(!jsonschema::is_valid(
        &diff,
        &json!({
            "project": "Delivery",
            "repository": "web",
            "pull_request_id": 42,
            "iteration": 2,
            "change_tracking_id": 0
        })
    ));
}

#[test]
fn pull_request_optional_inputs_are_omittable_but_not_null() {
    let cases = vec![
        (
            "list_repositories",
            root_schema::<ListRepositoriesParams>(),
            json!({"project": "Delivery"}),
            vec!["/limit", "/cursor"],
        ),
        (
            "list_branches",
            root_schema::<ListBranchesParams>(),
            json!({"project": "Delivery", "repository": "web"}),
            vec!["/prefix", "/limit", "/cursor"],
        ),
        (
            "list_pull_requests",
            root_schema::<ListPullRequestsParams>(),
            json!({"project": "Delivery"}),
            vec![
                "/repository",
                "/status",
                "/creator_id",
                "/reviewer_id",
                "/source",
                "/target",
                "/limit",
                "/cursor",
            ],
        ),
        (
            "create_pull_request",
            root_schema::<CreatePullRequestParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "source": "feature/x",
                "target": "main",
                "title": "Change"
            }),
            vec!["/description", "/draft"],
        ),
        (
            "update_pull_request",
            root_schema::<UpdatePullRequestParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42
            }),
            vec!["/title", "/description", "/target"],
        ),
        (
            "abandon_pull_request",
            root_schema::<AbandonPullRequestParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42
            }),
            vec!["/confirm"],
        ),
        (
            "list_pull_request_threads",
            root_schema::<ListPullRequestThreadsParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42
            }),
            vec!["/status", "/include_deleted", "/limit", "/cursor"],
        ),
        (
            "create_pull_request_thread",
            root_schema::<CreatePullRequestThreadParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42,
                "content": "General comment"
            }),
            vec!["/anchor"],
        ),
        (
            "delete_pull_request_comment",
            root_schema::<DeletePullRequestCommentParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42,
                "thread_id": 9,
                "comment_id": 8
            }),
            vec!["/confirm"],
        ),
        (
            "list_pull_request_commits",
            root_schema::<ListPullRequestCommitsParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42
            }),
            vec!["/limit", "/cursor"],
        ),
        (
            "list_pull_request_iterations",
            root_schema::<ListPullRequestIterationsParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42
            }),
            vec!["/limit", "/cursor"],
        ),
        (
            "list_pull_request_changes",
            root_schema::<ListPullRequestChangesParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42,
                "iteration": 2
            }),
            vec!["/compare_to", "/limit", "/cursor"],
        ),
        (
            "get_pull_request_diff",
            root_schema::<GetPullRequestDiffParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42,
                "iteration": 2,
                "change_tracking_id": 3
            }),
            vec!["/compare_to"],
        ),
        (
            "list_pull_request_reviewers",
            root_schema::<ListPullRequestReviewersParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42
            }),
            vec!["/limit", "/cursor"],
        ),
        (
            "add_pull_request_reviewer",
            root_schema::<AddPullRequestReviewerParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42,
                "reviewer_id": "30000000-0000-4000-8000-000000000001"
            }),
            vec!["/required"],
        ),
        (
            "remove_pull_request_reviewer",
            root_schema::<RemovePullRequestReviewerParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42,
                "reviewer_id": "30000000-0000-4000-8000-000000000001"
            }),
            vec!["/confirm"],
        ),
        (
            "list_pull_request_work_items",
            root_schema::<ListPullRequestWorkItemsParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42
            }),
            vec!["/limit", "/cursor"],
        ),
        (
            "unlink_pull_request_work_item",
            root_schema::<UnlinkPullRequestWorkItemParams>(),
            json!({
                "project": "Delivery",
                "repository": "web",
                "pull_request_id": 42,
                "work_item_id": 77
            }),
            vec!["/confirm"],
        ),
    ];

    for (tool, schema, base, optional_paths) in cases {
        assert!(
            jsonschema::is_valid(&schema, &base),
            "{tool}: omitted optionals must be valid"
        );
        for path in optional_paths {
            let field = path.trim_start_matches('/');
            let mut explicit_null = base.clone();
            explicit_null
                .as_object_mut()
                .expect("base object")
                .insert(field.to_string(), Value::Null);
            assert!(
                !jsonschema::is_valid(&schema, &explicit_null),
                "{tool}: {path} must be omitted instead of null"
            );
        }
    }
}

#[test]
fn pull_request_schemas_are_published_from_the_same_types() {
    check_published_schemas(pull_request_schemas());
}

/// The commands the binary really publishes are the commands the parity list
/// names. This is the drift guard: renaming a command without updating the list
/// (or the other way round) fails here, not in a user's hands.
#[test]
fn the_binary_publishes_exactly_the_documented_commands() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .arg("--help")
        .output()
        .expect("run ado-cli --help");
    assert!(output.status.success(), "--help must succeed");
    let help = String::from_utf8(output.stdout).expect("help is UTF-8");

    let commands_block = help
        .split_once("Commands:")
        .expect("help has a Commands section")
        .1
        .split("\nOptions:")
        .next()
        .expect("commands block ends");
    let mut published: Vec<String> = commands_block
        .lines()
        .filter_map(|line| line.strip_prefix("  "))
        .filter_map(|line| line.split_whitespace().next())
        .filter(|word| !word.is_empty() && !word.starts_with('\u{1b}') && !word.starts_with('\0'))
        .filter(|word| *word != "help")
        .map(str::to_string)
        .collect();
    published.sort();
    published.dedup();

    let mut documented: Vec<String> = CLI_TO_TOOL
        .iter()
        .map(|(cli, _)| (*cli).to_string())
        .chain(CLI_ONLY.iter().map(|name| (*name).to_string()))
        .collect();
    documented.sort();
    documented.dedup();

    assert_eq!(
        published, documented,
        "the binary and the parity list disagree; update CLI_TO_TOOL/CLI_ONLY in this test"
    );
}
