//! Process-level tests for the dashboard CLI surface.
//!
//! Each test runs the compiled `ado-cli` against a loopback backend, with an
//! isolated `HOME`, so nothing here can reach a real server or the developer's
//! own configuration.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};
#[cfg(target_os = "macos")]
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
const DASHBOARD: &str = "10000000-0000-4000-8000-000000000002";
const WIDGET: &str = "10000000-0000-4000-8000-000000000003";
const TEAM: &str = "10000000-0000-4000-8000-000000000004";

/// A fresh, empty HOME so `config.yaml` from the developer machine is invisible.
fn isolated_home() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let home = std::env::temp_dir().join(format!(
        "ado-cli-dashboard-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&home).expect("create isolated HOME");
    home
}

struct Run {
    status: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run(server: &MockServer, args: &[&str]) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args(args)
        .env("HOME", isolated_home())
        .env("USERPROFILE", isolated_home())
        .env("ADO_TOKEN", "synthetic-pat-for-cli-tests")
        .env("ADO_BASE_URL", server.uri())
        .env_remove("ADO_ORGANIZATION")
        .env_remove("ADO_API_VERSION")
        .env_remove("ADO_CA_CERT")
        .env_remove("ADO_DEFAULT_PROJECT")
        .stdin(Stdio::null())
        .output()
        .expect("run ado-cli");
    Run {
        status: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

/// Run a CLI command inside macOS `script`'s pseudo-terminal and feed exactly
/// the supplied bytes to its terminal input.
#[cfg(target_os = "macos")]
async fn run_in_pty(server: &MockServer, args: &[&str], input: &[u8]) -> Run {
    let home = isolated_home();
    let mut child = tokio::process::Command::new("script")
        .args(["-q", "/dev/null", env!("CARGO_BIN_EXE_ado-cli")])
        .args(args)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("ADO_TOKEN", "synthetic-pat-for-cli-tests")
        .env("ADO_BASE_URL", server.uri())
        .env_remove("ADO_ORGANIZATION")
        .env_remove("ADO_API_VERSION")
        .env_remove("ADO_CA_CERT")
        .env_remove("ADO_DEFAULT_PROJECT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start pseudo-terminal CLI");
    let mut stdin = Some(child.stdin.take().expect("pseudo-terminal input"));
    let stdout = child.stdout.take().expect("pseudo-terminal output");
    let stderr = child.stderr.take().expect("script diagnostics");
    let stderr_reader = tokio::spawn(async move {
        let mut bytes = Vec::new();
        let mut stderr = stderr;
        stderr
            .read_to_end(&mut bytes)
            .await
            .expect("read script stderr");
        bytes
    });
    let mut stdout = tokio::io::BufReader::new(stdout);
    let mut stdout_bytes = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let mut line = Vec::new();
            let read = stdout
                .read_until(b'\n', &mut line)
                .await
                .expect("read prompt output");
            assert_ne!(read, 0, "CLI exited before asking for the name");
            stdout_bytes.extend_from_slice(&line);
            if stdout_bytes
                .windows(b"Type the exact name to confirm:".len())
                .any(|window| window == b"Type the exact name to confirm:")
            {
                break;
            }
        }
    })
    .await
    .expect("the pseudo-terminal prompt must appear before the deadline");
    if input.is_empty() {
        drop(stdin.take());
    } else {
        stdin
            .as_mut()
            .expect("pseudo-terminal input remains open")
            .write_all(input)
            .await
            .expect("write pseudo-terminal input");
    }
    let status = tokio::time::timeout(std::time::Duration::from_secs(10), child.wait())
        .await
        .expect("the pseudo-terminal command must finish")
        .expect("wait for pseudo-terminal CLI");
    drop(stdin.take());
    let mut rest = Vec::new();
    stdout
        .read_to_end(&mut rest)
        .await
        .expect("read CLI output");
    stdout_bytes.extend(rest);
    let stderr_bytes = stderr_reader.await.expect("join stderr reader");
    Run {
        status: status.code(),
        stdout: String::from_utf8_lossy(&stdout_bytes).to_string(),
        stderr: String::from_utf8_lossy(&stderr_bytes).to_string(),
    }
}

#[cfg(target_os = "macos")]
async fn run_in_pty_without_input(server: &MockServer, args: &[&str]) -> Run {
    let home = isolated_home();
    let mut child = tokio::process::Command::new("script")
        .args(["-q", "/dev/null", env!("CARGO_BIN_EXE_ado-cli")])
        .args(args)
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("ADO_TOKEN", "synthetic-pat-for-cli-tests")
        .env("ADO_BASE_URL", server.uri())
        .env_remove("ADO_ORGANIZATION")
        .env_remove("ADO_API_VERSION")
        .env_remove("ADO_CA_CERT")
        .env_remove("ADO_DEFAULT_PROJECT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start pseudo-terminal CLI");
    drop(child.stdin.take().expect("pseudo-terminal input"));
    let output = tokio::time::timeout(std::time::Duration::from_secs(10), child.wait_with_output())
        .await
        .expect("the pseudo-terminal command must finish")
        .expect("wait for pseudo-terminal CLI");
    Run {
        status: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

fn json(value: &str) -> Value {
    serde_json::from_str(value).unwrap_or_else(|error| panic!("not JSON ({error}): {value}"))
}

async fn project_route(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/_apis/projects/Delivery"))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": PROJECT,
            "name": "Delivery"
        })))
        .mount(server)
        .await;
}

#[cfg(target_os = "macos")]
async fn dashboard_delete_preview_routes(server: &MockServer) {
    for project_name in ["Delivery", PROJECT] {
        Mock::given(method("GET"))
            .and(path(format!("/_apis/projects/{project_name}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": PROJECT,
                "name": "Delivery"
            })))
            .mount(server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": DASHBOARD,
            "name": "Release sync",
            "description": "",
            "eTag": "7",
            "dashboardScope": "project",
            "refreshInterval": 0,
            "groupId": "00000000-0000-0000-0000-000000000000",
            "widgets": []
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets/{WIDGET}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": WIDGET,
            "name": "Query",
            "eTag": "3",
            "contributionId": "ms.example.QueryTile",
            "position": {"row": 1, "column": 1},
            "size": {"rowSpan": 1, "columnSpan": 1}
        })))
        .mount(server)
        .await;
}

#[cfg(target_os = "macos")]
fn dashboard_delete_revision(server: &MockServer) -> String {
    let result = run(
        server,
        &[
            "get-dashboard",
            DASHBOARD,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--json",
        ],
    );
    assert_eq!(result.status, Some(0), "{}", result.stderr);
    json(&result.stdout)["data"]["dashboard"]["delete_revision"]
        .as_str()
        .expect("dashboard delete revision")
        .to_string()
}

/// Every dashboard command is published, and it is published as a dashboard
/// command so an agent can find the group without reading every description.
#[test]
fn dashboard_commands_are_discoverable_in_help() {
    let output = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .arg("--help")
        .output()
        .expect("run --help");
    let help = String::from_utf8_lossy(&output.stdout);
    for command in [
        "list-teams",
        "list-dashboards",
        "get-dashboard",
        "create-dashboard",
        "update-dashboard",
        "delete-dashboard",
        "list-dashboard-widget-types",
        "get-dashboard-widget",
        "add-dashboard-widget",
        "update-dashboard-widget",
        "delete-dashboard-widget",
    ] {
        let line = help
            .lines()
            .find(|line| line.trim_start().starts_with(&format!("{command} ")))
            .unwrap_or_else(|| panic!("{command} is missing from --help:\n{help}"));
        assert!(
            line.contains("Dashboards:"),
            "{command} must announce its group: {line}"
        );
    }
}

#[test]
fn dashboard_object_commands_require_an_explicit_scope() {
    let output = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args(["get-dashboard", DASHBOARD, "--project-id", PROJECT])
        .output()
        .expect("run get-dashboard without scope");

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--scope"), "unexpected error: {stderr}");
}

#[test]
fn dashboard_widget_cli_does_not_expose_unverified_query_id_mode() {
    let output = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args([
            "add-dashboard-widget",
            DASHBOARD,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--contribution-id",
            "example.widget",
            "--name",
            "Query Tile",
            "--row",
            "0",
            "--column",
            "0",
            "--rows",
            "1",
            "--columns",
            "1",
            "--query-id",
            "10000000-0000-4000-8000-000000000005",
        ])
        .env("HOME", isolated_home())
        .env("USERPROFILE", isolated_home())
        .stdin(Stdio::null())
        .output()
        .expect("run ado-cli");
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("unexpected argument '--query-id'"),
        "{stderr}"
    );
}

#[test]
fn dashboard_widget_help_uses_only_supported_query_tile_configuration() {
    let output = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args(["add-dashboard-widget", "--help"])
        .env("HOME", isolated_home())
        .env("USERPROFILE", isolated_home())
        .output()
        .expect("run ado-cli");
    assert_eq!(output.status.code(), Some(0));
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("--settings-file"), "{help}");
    assert!(!help.contains("--query-id"), "{help}");
    assert!(!help.contains("--clear-settings"), "{help}");
}

/// A read returns the shared envelope on stdout and exits 0.
#[tokio::test]
async fn list_dashboards_json_is_the_shared_envelope() {
    let server = MockServer::start().await;
    project_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .and(query_param("api-version", "6.0-preview.3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{
                "id": DASHBOARD,
                "name": "Release sync",
                "description": "",
                "eTag": "7",
                "dashboardScope": "project",
                "refreshInterval": 0,
                "groupId": "00000000-0000-0000-0000-000000000000"
            }]
        })))
        .mount(&server)
        .await;

    let result = run(
        &server,
        &["list-dashboards", "--project", "Delivery", "--json"],
    );
    assert_eq!(result.status, Some(0), "stderr: {}", result.stderr);
    assert!(result.stderr.is_empty(), "stderr: {}", result.stderr);
    let envelope = json(&result.stdout);
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["data"]["project"]["name"], "Delivery");
    assert_eq!(envelope["data"]["dashboards"]["total"], 1);
    assert_eq!(
        envelope["data"]["dashboards"]["items"][0]["dashboard_id"],
        DASHBOARD
    );
    assert_eq!(
        envelope["data"]["dashboards"]["items"][0]["scope"]["kind"], "project",
        "the scope is part of the identity"
    );
}

#[tokio::test]
async fn human_dashboard_output_escapes_upstream_revision_control_bytes() {
    let server = MockServer::start().await;
    project_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": DASHBOARD,
            "name": "Release sync",
            "eTag": "\u{1b}[31m7",
            "dashboardScope": "project",
            "refreshInterval": 0,
            "groupId": "00000000-0000-0000-0000-000000000000",
            "widgets": []
        })))
        .mount(&server)
        .await;

    let result = run(
        &server,
        &[
            "get-dashboard",
            DASHBOARD,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
        ],
    );

    assert_eq!(result.status, Some(0), "stderr: {}", result.stderr);
    assert!(
        !result.stdout.contains('\u{1b}'),
        "raw terminal escape: {:?}",
        result.stdout
    );
    assert!(
        result.stdout.contains("Revision: \\u{1B}[31m7"),
        "{}",
        result.stdout
    );
}

#[tokio::test]
async fn human_widget_update_output_keeps_identity_scope_and_revision_together() {
    let server = MockServer::start().await;
    project_route(&server).await;
    let dashboard_path = format!("/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}");
    let widget_path = format!("{dashboard_path}/widgets/{WIDGET}");
    Mock::given(method("GET"))
        .and(path(&dashboard_path))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": DASHBOARD,
            "name": "Release sync",
            "eTag": "7",
            "dashboardScope": "project",
            "refreshInterval": 0,
            "groupId": "00000000-0000-0000-0000-000000000000",
            "widgets": []
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(&widget_path))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": WIDGET,
            "name": "Key requirements",
            "eTag": "3",
            "contributionId": "ms.example.Tile",
            "position": {"row": 1, "column": 1},
            "size": {"rowSpan": 1, "columnSpan": 1}
        })))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(&widget_path))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": WIDGET,
            "name": "Key requirements 2027",
            "eTag": "4",
            "contributionId": "ms.example.Tile",
            "position": {"row": 1, "column": 1},
            "size": {"rowSpan": 1, "columnSpan": 1}
        })))
        .mount(&server)
        .await;

    let result = run(
        &server,
        &[
            "update-dashboard-widget",
            DASHBOARD,
            WIDGET,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--if-revision",
            "3",
            "--name",
            "Key requirements 2027",
        ],
    );

    assert_eq!(result.status, Some(0), "stderr: {}", result.stderr);
    for expected in [
        "Name: Key requirements 2027",
        &format!("ID: {WIDGET}"),
        &format!("Dashboard: {DASHBOARD}"),
        &format!("Scope: project {PROJECT}"),
        "Revision: 4",
    ] {
        assert!(
            result.stdout.contains(expected),
            "missing {expected:?}: {}",
            result.stdout
        );
    }
}

/// Without `--confirm-name`, a delete outside a terminal is a refusal with
/// exit code 3 — and it never reaches the server.
#[tokio::test]
async fn delete_without_confirm_name_refuses_outside_a_tty() {
    let server = MockServer::start().await;
    let result = run(
        &server,
        &[
            "delete-dashboard",
            DASHBOARD,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--if-delete-revision",
            "v1:example",
            "--json",
        ],
    );
    assert_eq!(result.status, Some(3), "stderr: {}", result.stderr);
    assert!(result.stdout.is_empty(), "stdout: {}", result.stdout);
    let envelope = json(&result.stderr);
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["reason"], "confirmation_required");
    assert!(envelope["hint"].is_string());
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty(),
        "the refusal must not touch the server"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn delete_tty_rejects_stale_dashboard_revision_before_prompt() {
    let server = MockServer::start().await;
    dashboard_delete_preview_routes(&server).await;

    let result = run_in_pty_without_input(
        &server,
        &[
            "delete-dashboard",
            DASHBOARD,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--if-delete-revision",
            "v1:stale",
        ],
    )
    .await;

    let combined = format!("{}{}", result.stdout, result.stderr);
    assert_eq!(result.status, Some(1), "{combined}");
    assert!(
        combined.contains("dashboard delete snapshot changed after the supplied revision was read"),
        "{combined}"
    );
    assert!(!combined.contains("Type the exact name"), "{combined}");
    let requests = server.received_requests().await.unwrap_or_default();
    assert_eq!(
        requests
            .iter()
            .filter(|request| {
                request.url.path() == format!("/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}")
            })
            .count(),
        1,
        "staleness should be detected by the preview: {requests:?}"
    );
    assert!(
        requests.iter().all(|request| request.method != "DELETE"),
        "a stale snapshot must never be deleted: {requests:?}"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn delete_tty_rejects_stale_widget_revision_before_prompt() {
    let server = MockServer::start().await;
    dashboard_delete_preview_routes(&server).await;

    let result = run_in_pty_without_input(
        &server,
        &[
            "delete-dashboard-widget",
            DASHBOARD,
            WIDGET,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--if-revision",
            "stale",
        ],
    )
    .await;

    let combined = format!("{}{}", result.stdout, result.stderr);
    assert_eq!(result.status, Some(1), "{combined}");
    assert!(
        combined.contains("widget changed after the supplied revision was read"),
        "{combined}"
    );
    assert!(!combined.contains("Type the exact name"), "{combined}");
    let requests = server.received_requests().await.unwrap_or_default();
    assert_eq!(
        requests
            .iter()
            .filter(|request| {
                request.url.path() == format!("/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}")
            })
            .count(),
        1,
        "the widget preview should read its parent once: {requests:?}"
    );
    assert_eq!(
        requests
            .iter()
            .filter(|request| {
                request.url.path()
                    == format!("/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets/{WIDGET}")
            })
            .count(),
        1,
        "staleness should be detected by the widget preview: {requests:?}"
    );
    assert!(
        requests.iter().all(|request| request.method != "DELETE"),
        "a stale widget must never be deleted: {requests:?}"
    );
}

/// If the user closes input at the prompt, the command returns within its
/// deadline and does not proceed to the mutation re-read or DELETE.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn delete_tty_closed_input_refuses_without_hanging() {
    let server = MockServer::start().await;
    dashboard_delete_preview_routes(&server).await;
    let revision = dashboard_delete_revision(&server);

    let result = run_in_pty(
        &server,
        &[
            "delete-dashboard",
            DASHBOARD,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--if-delete-revision",
            &revision,
        ],
        b"",
    )
    .await;

    let combined = format!("{}{}", result.stdout, result.stderr);
    assert_eq!(result.status, Some(3), "{combined}");
    assert!(
        combined.contains("Type the exact name to confirm"),
        "{combined}"
    );
    assert!(combined.contains(DASHBOARD), "{combined}");
    assert!(
        combined.contains(&format!("Scope: project {PROJECT}")),
        "{combined}"
    );
    assert!(combined.contains(&revision), "{combined}");
    assert!(combined.contains("delete was not confirmed"), "{combined}");
    let requests = server.received_requests().await.unwrap_or_default();
    let dashboard_reads = requests
        .iter()
        .filter(|request| {
            request.url.path() == format!("/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}")
        })
        .count();
    assert_eq!(
        dashboard_reads, 2,
        "prompt refusal must not continue: {requests:?}"
    );
    assert!(
        requests.iter().all(|request| request.method != "DELETE"),
        "closed input must not delete: {requests:?}"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn widget_delete_tty_identifies_the_widget_and_its_parent() {
    let server = MockServer::start().await;
    dashboard_delete_preview_routes(&server).await;

    let result = run_in_pty(
        &server,
        &[
            "delete-dashboard-widget",
            DASHBOARD,
            WIDGET,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--if-revision",
            "3",
        ],
        b"",
    )
    .await;

    let combined = format!("{}{}", result.stdout, result.stderr);
    assert_eq!(result.status, Some(3), "{combined}");
    assert!(combined.contains("Query"), "{combined}");
    assert!(combined.contains(WIDGET), "{combined}");
    assert!(combined.contains(DASHBOARD), "{combined}");
    assert!(
        combined.contains(&format!("Scope: project {PROJECT}")),
        "{combined}"
    );
    assert!(combined.contains("Revision: 3"), "{combined}");
    assert!(combined.contains("re-reads"), "{combined}");
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .all(|request| request.method != "DELETE")
    );
}

#[tokio::test]
async fn project_scope_refuses_an_ignored_team_id() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/_apis/projects/{PROJECT}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": PROJECT,
            "name": "Delivery"
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": DASHBOARD,
            "name": "Board",
            "dashboardScope": "project",
            "groupId": "00000000-0000-0000-0000-000000000000",
            "eTag": "1"
        })))
        .mount(&server)
        .await;

    let result = run(
        &server,
        &[
            "create-dashboard",
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--team-id",
            "10000000-0000-4000-8000-000000000004",
            "--name",
            "Board",
            "--json",
        ],
    );

    assert_eq!(result.status, Some(1), "stderr: {}", result.stderr);
    assert!(result.stdout.is_empty());
    assert_eq!(json(&result.stderr)["reason"], "invalid_input");
    let requests = server.received_requests().await.unwrap_or_default();
    assert!(
        requests.iter().all(|request| request.method != "POST"),
        "a supplied team id must not be silently dropped"
    );
}

#[tokio::test]
async fn team_widget_add_prints_a_runnable_dashboard_follow_up() {
    let server = MockServer::start().await;
    let dashboard_path = format!("/{PROJECT}/{TEAM}/_apis/dashboard/dashboards/{DASHBOARD}");
    Mock::given(method("GET"))
        .and(path(&dashboard_path))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": DASHBOARD,
            "name": "Team sync",
            "dashboardScope": "project_Team",
            "groupId": TEAM,
            "widgets": []
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/widgettypes")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "widgetTypes": [{
                "name": "Tile",
                "contributionId": "ms.example.Tile",
                "isVisibleFromCatalog": true,
                "isEnabled": true,
                "allowedSizes": [{"rowSpan": 1, "columnSpan": 1}]
            }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{dashboard_path}/widgets")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": WIDGET,
            "name": "Key requirements"
        })))
        .mount(&server)
        .await;

    let added = run(
        &server,
        &[
            "add-dashboard-widget",
            DASHBOARD,
            "--project-id",
            PROJECT,
            "--scope",
            "team",
            "--team-id",
            TEAM,
            "--contribution-id",
            "ms.example.Tile",
            "--name",
            "Key requirements",
            "--row",
            "0",
            "--column",
            "0",
            "--rows",
            "1",
            "--columns",
            "1",
        ],
    );
    assert_eq!(added.status, Some(0), "{}", added.stderr);
    let follow_up = added
        .stdout
        .lines()
        .find_map(|line| line.strip_prefix("Next: ado-cli "))
        .expect("follow-up command");
    let args: Vec<_> = follow_up.split_whitespace().collect();
    let read = run(&server, &args);
    assert_eq!(read.status, Some(0), "{}\n{}", added.stdout, read.stderr);
    assert_eq!(
        json(&read.stdout)["data"]["dashboard"]["scope"]["team_id"],
        TEAM
    );
    assert!(
        !added.stdout.contains("at row"),
        "the POST returned no position"
    );
}

#[tokio::test]
async fn list_teams_refuses_a_continuation_past_the_supported_offset() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/_apis/projects/Delivery"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": PROJECT,
            "name": "Delivery"
        })))
        .mount(&server)
        .await;
    let teams: Vec<Value> = (0..26)
        .map(|index| {
            json!({
                "id": format!("10000000-0000-4000-8000-{index:012}"),
                "name": format!("Team {index}")
            })
        })
        .collect();
    Mock::given(method("GET"))
        .and(path(format!("/_apis/projects/{PROJECT}/teams")))
        .and(query_param("$top", "26"))
        .and(query_param("$skip", "1000000"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 26,
            "value": teams
        })))
        .mount(&server)
        .await;

    let result = run(
        &server,
        &[
            "list-teams",
            "--project",
            "Delivery",
            "--offset",
            "1000000",
            "--limit",
            "25",
            "--json",
        ],
    );
    assert_eq!(result.status, Some(1), "stderr: {}", result.stderr);
    assert_eq!(json(&result.stderr)["reason"], "response_too_large");
    assert!(result.stdout.is_empty());
}

#[tokio::test]
async fn dashboard_bootstrap_configuration_errors_use_the_json_envelope() {
    let server = MockServer::start().await;
    let result = run(
        &server,
        &[
            "--base-url",
            "not-a-url",
            "list-dashboards",
            "--project",
            "Delivery",
            "--json",
        ],
    );

    assert_eq!(result.status, Some(1));
    assert!(result.stdout.is_empty());
    let envelope = json(&result.stderr);
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["reason"], "configuration_error");
    assert!(envelope["hint"].is_string());
}

/// A settings payload above the published limit is refused with a token the
/// caller can act on, before any request.
#[tokio::test]
async fn widget_settings_file_is_bounded() {
    let server = MockServer::start().await;
    let directory = isolated_home();
    let settings = directory.join("payload.json");
    let mut file = std::fs::File::create(&settings).expect("create settings file");
    file.write_all(&vec![b'x'; 65_537]).expect("write settings");
    drop(file);

    let result = run(
        &server,
        &[
            "add-dashboard-widget",
            DASHBOARD,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--contribution-id",
            "ms.example.Tile",
            "--name",
            "Key requirements",
            "--row",
            "0",
            "--column",
            "0",
            "--rows",
            "1",
            "--columns",
            "1",
            "--settings-file",
            settings.to_str().expect("utf-8 path"),
            "--json",
        ],
    );
    assert_eq!(result.status, Some(1), "stderr: {}", result.stderr);
    let envelope = json(&result.stderr);
    assert_eq!(envelope["reason"], "invalid_input");
    assert!(
        envelope["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("65536"),
        "the detail names the limit: {envelope}"
    );
}

#[tokio::test]
async fn human_cli_errors_escape_control_bytes_in_user_paths() {
    let server = MockServer::start().await;
    let path = format!("{}-\u{1b}[31m-settings.json", isolated_home().display());

    let result = run(
        &server,
        &[
            "add-dashboard-widget",
            DASHBOARD,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--contribution-id",
            "ms.example.Tile",
            "--name",
            "Key requirements",
            "--row",
            "0",
            "--column",
            "0",
            "--rows",
            "1",
            "--columns",
            "1",
            "--settings-file",
            &path,
        ],
    );

    assert_eq!(result.status, Some(1));
    assert!(
        !result.stderr.contains('\u{1b}'),
        "raw terminal escape: {:?}",
        result.stderr
    );
    assert!(result.stderr.contains("\\u{1B}"), "{}", result.stderr);
}

#[test]
fn settings_stdin_stops_at_the_limit_without_waiting_for_eof() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args([
            "add-dashboard-widget",
            DASHBOARD,
            "--project-id",
            PROJECT,
            "--scope",
            "project",
            "--contribution-id",
            "ms.example.Tile",
            "--name",
            "Key requirements",
            "--row",
            "1",
            "--column",
            "0",
            "--rows",
            "1",
            "--columns",
            "1",
            "--settings-file",
            "-",
            "--json",
        ])
        .env("HOME", isolated_home())
        .env("USERPROFILE", isolated_home())
        .env("ADO_TOKEN", "synthetic-pat-for-cli-tests")
        .env("ADO_BASE_URL", "http://127.0.0.1:1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn ado-cli");
    let mut stdin = child.stdin.take().expect("stdin pipe");
    stdin
        .write_all(&vec![b'x'; 65_537])
        .expect("write more than the maximum settings size");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll child") {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("settings stdin kept waiting for EOF after exceeding its limit");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    drop(stdin);
    let output = child.wait_with_output().expect("collect CLI output");

    assert_eq!(status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let envelope: Value = serde_json::from_slice(&output.stderr).expect("JSON refusal");
    assert_eq!(envelope["reason"], "invalid_input");
}

/// clap owns usage errors: plain text, exit 2, nothing on stdout.
#[test]
fn a_missing_required_argument_exits_two() {
    let output = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args([
            "update-dashboard",
            DASHBOARD,
            "--if-revision",
            "7",
            "--json",
        ])
        .env("HOME", isolated_home())
        .env("ADO_TOKEN", "synthetic")
        .env("ADO_BASE_URL", "http://127.0.0.1:1")
        .stdin(Stdio::null())
        .output()
        .expect("run ado-cli");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--project-id"),
        "the usage error names the missing flag: {stderr}"
    );
    assert!(
        !stderr.contains("\"ok\""),
        "usage errors are not JSON: {stderr}"
    );
}

/// The dashboard surface disables itself on an unsupported profile while the
/// rest of the CLI keeps working.
#[tokio::test]
async fn an_unsupported_api_version_only_disables_dashboards() {
    let server = MockServer::start().await;
    let output = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args(["list-dashboards", "--project", "Delivery", "--json"])
        .env("HOME", isolated_home())
        .env("ADO_TOKEN", "synthetic")
        .env("ADO_BASE_URL", server.uri())
        .env("ADO_API_VERSION", "5.0")
        .stdin(Stdio::null())
        .output()
        .expect("run ado-cli");
    assert_eq!(output.status.code(), Some(1));
    let envelope = json(&String::from_utf8_lossy(&output.stderr));
    assert_eq!(envelope["reason"], "unsupported_api_version");
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty(),
        "no request is made with a profile the surface cannot speak"
    );
}
