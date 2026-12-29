//! Process-level tests for the pull request CLI surface.
//!
//! Each test runs the compiled `ado-cli` against a loopback backend, with an
//! isolated `HOME`, so nothing here can reach a real server or the developer's
//! own configuration.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
const REPO_A: &str = "10000000-0000-4000-8000-000000000002";
const REPO_B: &str = "10000000-0000-4000-8000-000000000003";
const OBJECT_ID: &str = "0123456789abcdef0123456789abcdef01234567";

/// A fresh, empty HOME so `config.yaml` from the developer machine is invisible.
fn isolated_home() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let home = std::env::temp_dir().join(format!(
        "ado-cli-pull-request-{}-{}",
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

fn run_with_env(server: &MockServer, args: &[&str], envs: &[(&str, &str)]) -> Run {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ado-cli"));
    command
        .args(args)
        .env("HOME", isolated_home())
        .env("USERPROFILE", isolated_home())
        .env("ADO_TOKEN", "synthetic-pat-for-cli-tests")
        .env("ADO_BASE_URL", server.uri())
        .env_remove("ADO_ORGANIZATION")
        .env_remove("ADO_API_VERSION")
        .env_remove("ADO_CA_CERT")
        .env_remove("ADO_DEFAULT_PROJECT")
        .stdin(Stdio::null());
    for (key, value) in envs {
        command.env(key, value);
    }
    let output = command.output().expect("run ado-cli");
    Run {
        status: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

fn run(server: &MockServer, args: &[&str]) -> Run {
    run_with_env(server, args, &[])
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

async fn repositories_route(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/git/repositories")))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 2,
            "value": [
                {
                    "id": REPO_A,
                    "name": "Web App",
                    "defaultBranch": "refs/heads/main",
                    "webUrl": "https://example.invalid/web",
                    "project": {"id": PROJECT, "name": "Delivery"}
                },
                {
                    "id": REPO_B,
                    "name": "api",
                    "project": {"id": PROJECT, "name": "Delivery"}
                }
            ]
        })))
        .mount(server)
        .await;
}

fn branch(name: &str, last: char) -> Value {
    let suffix = format!("{last}{last}{last}");
    let mut object_id = String::from(OBJECT_ID);
    object_id.replace_range(37..40, &suffix);
    json!({"name": name, "objectId": object_id})
}

/// Every pull request command is published, and it is published as a pull
/// request command so an agent can find the group without reading every
/// description.
#[test]
fn pull_request_commands_are_discoverable_in_help() {
    let output = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .arg("--help")
        .output()
        .expect("run --help");
    let help = String::from_utf8_lossy(&output.stdout);
    for command in [
        "list-repositories",
        "list-branches",
        "list-pull-requests",
        "get-pull-request",
        "create-pull-request",
        "update-pull-request",
        "abandon-pull-request",
        "reactivate-pull-request",
        "list-pull-request-threads",
        "get-pull-request-thread",
        "create-pull-request-thread",
        "reply-pull-request-comment",
        "update-pull-request-comment",
        "delete-pull-request-comment",
        "update-pull-request-thread",
        "list-pull-request-commits",
        "list-pull-request-iterations",
        "list-pull-request-changes",
        "get-pull-request-diff",
        "list-pull-request-reviewers",
        "add-pull-request-reviewer",
        "remove-pull-request-reviewer",
    ] {
        let line = help
            .lines()
            .find(|line| line.trim_start().starts_with(&format!("{command} ")))
            .unwrap_or_else(|| panic!("{command} is missing from --help:\n{help}"));
        assert!(
            line.contains("Pull requests:"),
            "{command} must announce its group: {line}"
        );
    }

    let create_help = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args(["create-pull-request", "--help"])
        .env("HOME", isolated_home())
        .output()
        .expect("run create-pull-request --help");
    assert_eq!(create_help.status.code(), Some(0));
    let create_help = String::from_utf8_lossy(&create_help.stdout);
    for flag in [
        "--project",
        "--repository",
        "--source",
        "--target",
        "--title",
        "--description",
        "--draft",
        "--json",
    ] {
        assert!(
            create_help.contains(flag),
            "the help must document {flag}: {create_help}"
        );
    }

    let update_help = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args(["update-pull-request", "--help"])
        .env("HOME", isolated_home())
        .output()
        .expect("run update-pull-request --help");
    assert_eq!(update_help.status.code(), Some(0));
    let update_help = String::from_utf8_lossy(&update_help.stdout);
    for flag in [
        "--project",
        "--repository",
        "--pull-request-id",
        "--title",
        "--description",
        "--target",
        "--json",
    ] {
        assert!(
            update_help.contains(flag),
            "the help must document {flag}: {update_help}"
        );
    }

    let abandon_help = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args(["abandon-pull-request", "--help"])
        .env("HOME", isolated_home())
        .output()
        .expect("run abandon-pull-request --help");
    assert_eq!(abandon_help.status.code(), Some(0));
    let abandon_help = String::from_utf8_lossy(&abandon_help.stdout);
    for flag in [
        "--project",
        "--repository",
        "--pull-request-id",
        "--confirm",
        "--json",
    ] {
        assert!(
            abandon_help.contains(flag),
            "the help must document {flag}: {abandon_help}"
        );
    }

    let threads_help = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args(["create-pull-request-thread", "--help"])
        .env("HOME", isolated_home())
        .output()
        .expect("run create-pull-request-thread --help");
    assert_eq!(threads_help.status.code(), Some(0));
    let threads_help = String::from_utf8_lossy(&threads_help.stdout);
    for flag in [
        "--project",
        "--repository",
        "--pull-request-id",
        "--content",
        "--anchor-iteration",
        "--anchor-compare-to",
        "--anchor-change-tracking-id",
        "--anchor-path",
        "--anchor-side",
        "--anchor-start-line",
        "--anchor-start-offset",
        "--anchor-end-line",
        "--anchor-end-offset",
        "--json",
    ] {
        assert!(
            threads_help.contains(flag),
            "the help must document {flag}: {threads_help}"
        );
    }

    let delete_comment_help = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args(["delete-pull-request-comment", "--help"])
        .env("HOME", isolated_home())
        .output()
        .expect("run delete-pull-request-comment --help");
    assert_eq!(delete_comment_help.status.code(), Some(0));
    let delete_comment_help = String::from_utf8_lossy(&delete_comment_help.stdout);
    for flag in [
        "--project",
        "--repository",
        "--pull-request-id",
        "--thread-id",
        "--comment-id",
        "--confirm",
    ] {
        assert!(
            delete_comment_help.contains(flag),
            "the help must document {flag}: {delete_comment_help}"
        );
    }

    let branches_help = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args(["list-branches", "--help"])
        .env("HOME", isolated_home())
        .output()
        .expect("run list-branches --help");
    assert_eq!(branches_help.status.code(), Some(0));
    let branches_help = String::from_utf8_lossy(&branches_help.stdout);
    for flag in [
        "--project",
        "--repository",
        "--prefix",
        "--limit",
        "--cursor",
        "--json",
    ] {
        assert!(
            branches_help.contains(flag),
            "the help must document {flag}: {branches_help}"
        );
    }
}

/// A read returns the shared envelope on stdout and exits 0; human output
/// names the same identity and the paging state.
#[tokio::test]
async fn list_repositories_json_is_the_shared_envelope() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;

    let result = run(
        &server,
        &["list-repositories", "--project", "Delivery", "--json"],
    );
    assert_eq!(result.status, Some(0), "stderr: {}", result.stderr);
    assert!(result.stderr.is_empty(), "stderr: {}", result.stderr);
    let envelope = json(&result.stdout);
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["data"]["items"].as_array().map(Vec::len), Some(2));
    assert_eq!(envelope["data"]["items"][0]["id"], REPO_A);
    assert_eq!(envelope["data"]["items"][0]["name"], "Web App");
    assert_eq!(
        envelope["data"]["items"][0]["default_branch"],
        "refs/heads/main"
    );
    assert_eq!(
        envelope["data"]["items"][0]["web_url"],
        "https://example.invalid/web"
    );
    assert_eq!(envelope["data"]["next_cursor"], Value::Null);

    let human = run(&server, &["list-repositories", "--project", "Delivery"]);
    assert_eq!(human.status, Some(0), "stderr: {}", human.stderr);
    assert!(human.stderr.is_empty(), "stderr: {}", human.stderr);
    for expected in [
        REPO_A,
        "Web App",
        "default branch: refs/heads/main",
        "web: https://example.invalid/web",
        "No more pages.",
    ] {
        assert!(
            human.stdout.contains(expected),
            "missing {expected:?}: {}",
            human.stdout
        );
    }
}

#[tokio::test]
async fn list_branches_filters_pages_and_binds_the_cursor_to_the_repository() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
        )))
        .and(query_param("api-version", "6.0"))
        .and(query_param("filter", "heads/release/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 5,
            "value": [
                branch("refs/heads/release/1.0", 'a'),
                branch("refs/heads/release/1.1", 'b'),
                branch("refs/tags/release/1.0", 'c'),
                branch("refs/heads/release/1.2", 'd'),
                branch("refs/heads/main", 'e')
            ]
        })))
        .mount(&server)
        .await;

    let first = run(
        &server,
        &[
            "list-branches",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--prefix",
            "release/",
            "--limit",
            "2",
            "--json",
        ],
    );
    assert_eq!(first.status, Some(0), "stderr: {}", first.stderr);
    assert!(first.stderr.is_empty(), "stderr: {}", first.stderr);
    let first_envelope = json(&first.stdout);
    assert_eq!(first_envelope["ok"], true);
    let items = first_envelope["data"]["items"]
        .as_array()
        .expect("branch page");
    assert_eq!(items.len(), 2, "{first_envelope}");
    assert_eq!(items[0]["ref_name"], "refs/heads/release/1.0");
    assert_eq!(items[0]["object_id"].as_str().map(str::len), Some(40));
    assert_eq!(items[1]["ref_name"], "refs/heads/release/1.1");
    let cursor = first_envelope["data"]["next_cursor"]
        .as_str()
        .expect("a continuation cursor")
        .to_string();

    let second = run(
        &server,
        &[
            "list-branches",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--prefix",
            "release/",
            "--limit",
            "2",
            "--cursor",
            &cursor,
            "--json",
        ],
    );
    assert_eq!(second.status, Some(0), "stderr: {}", second.stderr);
    let second_envelope = json(&second.stdout);
    let items = second_envelope["data"]["items"]
        .as_array()
        .expect("second branch page");
    assert_eq!(items.len(), 1, "{second_envelope}");
    assert_eq!(items[0]["ref_name"], "refs/heads/release/1.2");
    assert_eq!(second_envelope["data"]["next_cursor"], Value::Null);

    // The same cursor must not reveal branches of another repository, even
    // when that repository resolves successfully.
    let refs_a_count = server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| {
            request
                .url
                .path()
                .ends_with(&format!("/repositories/{REPO_A}/refs"))
        })
        .count();
    let cross_repo = run(
        &server,
        &[
            "list-branches",
            "--project",
            "Delivery",
            "--repository",
            "api",
            "--prefix",
            "release/",
            "--limit",
            "2",
            "--cursor",
            &cursor,
            "--json",
        ],
    );
    assert_eq!(cross_repo.status, Some(1), "stderr: {}", cross_repo.stderr);
    assert!(
        cross_repo.stdout.is_empty(),
        "stdout: {}",
        cross_repo.stdout
    );
    let envelope = json(&cross_repo.stderr);
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["reason"], "invalid_input");
    assert!(envelope["hint"].is_string());
    let requests = server.received_requests().await.unwrap_or_default();
    assert_eq!(
        requests
            .iter()
            .filter(|request| {
                request
                    .url
                    .path()
                    .ends_with(&format!("/repositories/{REPO_A}/refs"))
            })
            .count(),
        refs_a_count,
        "the foreign cursor must be refused before reading repository A"
    );
    assert!(
        requests
            .iter()
            .all(|request| !request.url.path().ends_with("/refs")
                || request.url.path().contains(REPO_A)),
        "the foreign repository must not be read: {requests:?}"
    );
}

#[tokio::test]
async fn invalid_limit_is_refused_before_any_request() {
    let server = MockServer::start().await;
    let result = run(
        &server,
        &[
            "list-repositories",
            "--project",
            "Delivery",
            "--limit",
            "0",
            "--json",
        ],
    );
    assert_eq!(result.status, Some(1), "stderr: {}", result.stderr);
    assert!(result.stdout.is_empty());
    let envelope = json(&result.stderr);
    assert_eq!(envelope["reason"], "invalid_input");
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty(),
        "invalid input must not touch the server"
    );
}

#[tokio::test]
async fn human_output_escapes_upstream_control_bytes() {
    let server = MockServer::start().await;
    project_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/git/repositories")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{
                "id": REPO_A,
                "name": "web",
                "defaultBranch": "refs/heads/main\u{1b}[31m",
                "project": {"id": PROJECT, "name": "Delivery"}
            }]
        })))
        .mount(&server)
        .await;

    let result = run(&server, &["list-repositories", "--project", "Delivery"]);
    assert_eq!(result.status, Some(0), "stderr: {}", result.stderr);
    assert!(
        !result.stdout.contains('\u{1b}'),
        "raw terminal escape: {:?}",
        result.stdout
    );
    assert!(
        result
            .stdout
            .contains("default branch: refs/heads/main\\u{1B}[31m"),
        "{}",
        result.stdout
    );
}

#[tokio::test]
async fn runtime_failure_uses_stderr_envelope_without_leaking_the_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/_apis/projects/Delivery"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"message": "upstream secret body content"})),
        )
        .mount(&server)
        .await;

    let result = run(
        &server,
        &["list-repositories", "--project", "Delivery", "--json"],
    );
    assert_eq!(result.status, Some(1), "stderr: {}", result.stderr);
    assert!(result.stdout.is_empty(), "stdout: {}", result.stdout);
    let envelope = json(&result.stderr);
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["reason"], "unauthenticated");
    assert!(envelope["hint"].is_string());
    for secret in [
        "synthetic-pat-for-cli-tests",
        "upstream secret body content",
    ] {
        assert!(
            !result.stderr.contains(secret) && !result.stdout.contains(secret),
            "leaked {secret:?}: {}",
            result.stderr
        );
    }

    let human = run(&server, &["list-repositories", "--project", "Delivery"]);
    assert_eq!(human.status, Some(1), "stderr: {}", human.stderr);
    assert!(human.stdout.is_empty(), "stdout: {}", human.stdout);
    assert!(
        !human.stderr.contains("synthetic-pat-for-cli-tests"),
        "{}",
        human.stderr
    );
    assert!(
        !human.stderr.contains("upstream secret body content"),
        "{}",
        human.stderr
    );
    assert!(
        human.stderr.contains("Error:") && human.stderr.contains("HTTP 401"),
        "{}",
        human.stderr
    );
    assert!(human.stderr.contains("Hint:"), "{}", human.stderr);
}

/// clap owns usage errors: plain text, exit 2, nothing on stdout.
#[test]
fn a_missing_required_argument_exits_two() {
    let output = Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .args(["list-repositories", "--json"])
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
        stderr.contains("--project"),
        "the usage error names the missing flag: {stderr}"
    );
    assert!(
        !stderr.contains("\"ok\""),
        "usage errors are not JSON: {stderr}"
    );
}

/// The pull request surface disables itself on an unsupported profile while
/// the rest of the CLI keeps working.
#[tokio::test]
async fn an_unsupported_api_version_only_disables_pull_requests() {
    let server = MockServer::start().await;
    let result = run_with_env(
        &server,
        &["list-repositories", "--project", "Delivery", "--json"],
        &[("ADO_API_VERSION", "5.0")],
    );
    assert_eq!(result.status, Some(1), "stderr: {}", result.stderr);
    assert!(result.stdout.is_empty());
    let envelope = json(&result.stderr);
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

#[tokio::test]
async fn pull_request_bootstrap_configuration_errors_use_the_json_envelope() {
    let server = MockServer::start().await;
    let result = run(
        &server,
        &[
            "--base-url",
            "not-a-url",
            "list-repositories",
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

#[test]
fn documented_pull_request_commands_report_missing_configuration_as_json() {
    let commands = include_str!("../skills/core/references/commands.md");
    let examples = commands
        .lines()
        .skip_while(|line| !line.starts_with("ado-cli list-repositories "))
        .take_while(|line| !line.starts_with("ado-cli skills "))
        .collect::<Vec<_>>();
    assert_eq!(
        examples.len(),
        30,
        "the documented PR command group changed"
    );

    let mut failures = Vec::new();
    for example in examples {
        let home = isolated_home();
        let mut command = Command::new(env!("CARGO_BIN_EXE_ado-cli"));
        command
            .args(example.split_whitespace().skip(1))
            .arg("--json")
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env_remove("ADO_TOKEN")
            .env_remove("ADO_BASE_URL")
            .env_remove("ADO_ORGANIZATION")
            .env_remove("ADO_API_VERSION")
            .env_remove("ADO_CA_CERT")
            .env_remove("ADO_DEFAULT_PROJECT")
            .stdin(Stdio::null());
        let output = command.output().expect("run documented command");
        let _ = std::fs::remove_dir_all(home);
        let envelope = serde_json::from_slice::<Value>(&output.stderr);
        if output.status.code() != Some(1)
            || !output.stdout.is_empty()
            || !matches!(&envelope, Ok(value) if value["ok"] == false
                && value["reason"] == "configuration_error" && value["hint"].is_string())
        {
            failures.push(format!(
                "{example}: status {:?}, stdout {:?}, stderr {:?}",
                output.status.code(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn pull_request_body(id: u32, repository: &str) -> Value {
    json!({
        "pullRequestId": id,
        "title": format!("Change {id}"),
        "status": "active",
        "isDraft": true,
        "description": "Adds login",
        "sourceRefName": "refs/heads/feature/login",
        "targetRefName": "refs/heads/main",
        "createdBy": {
            "id": "20000000-0000-4000-8000-000000000001",
            "displayName": "Ada"
        },
        "lastMergeSourceCommit": {"commitId": OBJECT_ID},
        "repository": {
            "id": repository,
            "name": "Web App",
            "webUrl": "https://example.invalid/web",
            "project": {"id": PROJECT, "name": "Delivery"}
        },
        "reviewers": [{
            "id": "20000000-0000-4000-8000-000000000002",
            "displayName": "Grace",
            "vote": 10,
            "isRequired": true
        }]
    })
}

#[tokio::test]
async fn list_and_get_pull_requests_share_the_envelope_with_human_output() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/git/pullrequests")))
        .and(query_param("api-version", "6.0"))
        .and(query_param("searchCriteria.status", "all"))
        .and(query_param(
            "searchCriteria.sourceRefName",
            "refs/heads/feature/login",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [pull_request_body(42, REPO_A)]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request_body(42, REPO_A)))
        .mount(&server)
        .await;

    let list_args = [
        "list-pull-requests",
        "--project",
        "Delivery",
        "--status",
        "all",
        "--source",
        "feature/login",
    ];
    let listed = run(&server, &[&list_args[..], &["--json"]].concat());
    assert_eq!(listed.status, Some(0), "stderr: {}", listed.stderr);
    assert!(listed.stderr.is_empty(), "stderr: {}", listed.stderr);
    let envelope = json(&listed.stdout);
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["data"]["items"][0]["pull_request_id"], 42);
    assert_eq!(envelope["data"]["items"][0]["repository"]["id"], REPO_A);
    assert_eq!(envelope["data"]["items"][0]["is_draft"], true);
    assert_eq!(envelope["data"]["next_cursor"], Value::Null);

    let human = run(&server, &list_args);
    assert_eq!(human.status, Some(0), "stderr: {}", human.stderr);
    for expected in ["#42", "[draft]", "Change 42", "feature/login", "by Ada"] {
        assert!(
            human.stdout.contains(expected),
            "{expected}: {}",
            human.stdout
        );
    }

    let detail_args = [
        "get-pull-request",
        "--project",
        "Delivery",
        "--repository",
        "Web App",
        "--pull-request-id",
        "42",
    ];
    let detail = run(&server, &[&detail_args[..], &["--json"]].concat());
    assert_eq!(detail.status, Some(0), "stderr: {}", detail.stderr);
    let envelope = json(&detail.stdout);
    assert_eq!(envelope["data"]["description"], "Adds login");
    assert_eq!(envelope["data"]["source_commit_id"], OBJECT_ID);
    assert_eq!(envelope["data"]["reviewers"][0]["vote"], 10);

    let human = run(&server, &detail_args);
    assert_eq!(human.status, Some(0), "stderr: {}", human.stderr);
    for expected in ["reviewer: Grace vote 10 (required)", "Adds login"] {
        assert!(
            human.stdout.contains(expected),
            "{expected}: {}",
            human.stdout
        );
    }
}

#[tokio::test]
async fn pull_request_refusals_use_stderr_and_clap_errors_exit_two() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/404"
        )))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let missing = run(
        &server,
        &[
            "get-pull-request",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "404",
            "--json",
        ],
    );
    assert_eq!(missing.status, Some(1));
    assert!(missing.stdout.is_empty(), "stdout: {}", missing.stdout);
    assert_eq!(json(&missing.stderr)["reason"], "not_found");

    let invalid = run(
        &server,
        &[
            "list-pull-requests",
            "--project",
            "Delivery",
            "--target",
            "refs/tags/v1",
            "--json",
        ],
    );
    assert_eq!(invalid.status, Some(1));
    assert_eq!(json(&invalid.stderr)["reason"], "invalid_input");

    let usage = run(
        &server,
        &[
            "list-pull-requests",
            "--project",
            "Delivery",
            "--status",
            "bogus",
        ],
    );
    assert_eq!(usage.status, Some(2));
}

#[tokio::test]
async fn create_pull_request_reports_the_write_outcome_and_detail() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    for (ref_short, last) in [("feature/login", 'a'), ("main", 'b')] {
        Mock::given(method("GET"))
            .and(path(format!(
                "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
            )))
            .and(query_param("api-version", "6.0"))
            .and(query_param("filter", format!("heads/{ref_short}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "count": 1,
                "value": [branch(&format!("refs/heads/{ref_short}"), last)]
            })))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 0,
            "value": []
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "pullRequestId": 42,
            "title": "Add login",
            "description": "Adds login",
            "status": "active",
            "isDraft": true,
            "sourceRefName": "refs/heads/feature/login",
            "targetRefName": "refs/heads/main",
            "createdBy": {
                "id": "20000000-0000-4000-8000-000000000001",
                "displayName": "Ada"
            },
            "repository": {
                "id": REPO_A,
                "name": "Web App",
                "webUrl": "https://example.invalid/web",
                "project": {"id": PROJECT, "name": "Delivery"}
            }
        })))
        .mount(&server)
        .await;

    let args = [
        "create-pull-request",
        "--project",
        "Delivery",
        "--repository",
        "Web App",
        "--source",
        "feature/login",
        "--target",
        "main",
        "--title",
        "Add login",
        "--description",
        "Adds login",
        "--draft",
    ];
    let json_run = run(&server, &[&args[..], &["--json"]].concat());
    assert_eq!(json_run.status, Some(0), "stderr: {}", json_run.stderr);
    assert!(json_run.stderr.is_empty(), "stderr: {}", json_run.stderr);
    let envelope = json(&json_run.stdout);
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["write_outcome"], "applied");
    assert_eq!(envelope["data"]["pull_request_id"], 42);
    assert_eq!(envelope["data"]["is_draft"], true);

    let human = run(&server, &args);
    assert_eq!(human.status, Some(0), "stderr: {}", human.stderr);
    for expected in ["Write outcome: applied", "#42", "[draft]", "Add login"] {
        assert!(
            human.stdout.contains(expected),
            "{expected}: {}",
            human.stdout
        );
    }

    let refusal = run(
        &server,
        &[
            "create-pull-request",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--source",
            "main",
            "--target",
            "main",
            "--title",
            "Add login",
            "--json",
        ],
    );
    assert_eq!(refusal.status, Some(1));
    assert!(refusal.stdout.is_empty(), "stdout: {}", refusal.stdout);
    let envelope = json(&refusal.stderr);
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["reason"], "invalid_input");
    assert_eq!(envelope["write_outcome"], "not_applied");
}

#[tokio::test]
async fn update_pull_request_patches_only_supplied_fields() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request_body(42, REPO_A)))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .and(wiremock::matchers::body_json(json!({"description": ""})))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request_body(42, REPO_A)))
        .mount(&server)
        .await;

    let args = [
        "update-pull-request",
        "--project",
        "Delivery",
        "--repository",
        "Web App",
        "--pull-request-id",
        "42",
        "--description",
        "",
    ];
    let json_run = run(&server, &[&args[..], &["--json"]].concat());
    assert_eq!(json_run.status, Some(0), "stderr: {}", json_run.stderr);
    assert!(json_run.stderr.is_empty(), "stderr: {}", json_run.stderr);
    let envelope = json(&json_run.stdout);
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["write_outcome"], "applied");
    assert_eq!(envelope["data"]["pull_request_id"], 42);

    let human = run(&server, &args);
    assert_eq!(human.status, Some(0), "stderr: {}", human.stderr);
    assert!(
        human.stdout.contains("Write outcome: applied"),
        "{}",
        human.stdout
    );

    let empty = run(
        &server,
        &[
            "update-pull-request",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--json",
        ],
    );
    assert_eq!(empty.status, Some(1));
    assert!(empty.stdout.is_empty(), "stdout: {}", empty.stdout);
    let envelope = json(&empty.stderr);
    assert_eq!(envelope["reason"], "invalid_input");
    assert_eq!(envelope["write_outcome"], "not_applied");
}

#[tokio::test]
async fn abandon_without_confirmation_exits_three() {
    let server = MockServer::start().await;
    let result = run(
        &server,
        &[
            "abandon-pull-request",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--json",
        ],
    );
    assert_eq!(result.status, Some(3), "stderr: {}", result.stderr);
    assert!(result.stdout.is_empty(), "stdout: {}", result.stdout);
    let envelope = json(&result.stderr);
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["reason"], "confirmation_required");
    assert_eq!(envelope["write_outcome"], "not_applied");
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty(),
        "an unconfirmed abandon must not touch the server"
    );
}

fn thread_body(id: u32, content: &str) -> Value {
    json!({
        "id": id,
        "status": "active",
        "isDeleted": false,
        "publishedDate": "2026-12-16T10:00:00Z",
        "comments": [{
            "id": 1,
            "parentCommentId": 0,
            "content": content,
            "commentType": "text",
            "author": {
                "id": "20000000-0000-4000-8000-000000000001",
                "displayName": "Ada"
            },
            "publishedDate": "2026-12-16T10:00:00Z",
            "isDeleted": false
        }]
    })
}

#[tokio::test]
async fn thread_commands_share_the_envelope_and_human_output() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request_body(42, REPO_A)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [thread_body(7, "Please add a test")]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/7"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(thread_body(7, "Please add a test")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(thread_body(7, "Please add a test")))
        .mount(&server)
        .await;

    let list = run(
        &server,
        &[
            "list-pull-request-threads",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--status",
            "active",
            "--json",
        ],
    );
    assert_eq!(list.status, Some(0), "stderr: {}", list.stderr);
    let envelope = json(&list.stdout);
    assert_eq!(envelope["data"]["items"][0]["id"], 7);
    assert_eq!(envelope["data"]["next_cursor"], Value::Null);

    let detail = run(
        &server,
        &[
            "get-pull-request-thread",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--thread-id",
            "7",
            "--json",
        ],
    );
    assert_eq!(detail.status, Some(0), "stderr: {}", detail.stderr);
    assert_eq!(
        json(&detail.stdout)["data"]["comments"][0]["content"],
        "Please add a test"
    );

    let create_args = [
        "create-pull-request-thread",
        "--project",
        "Delivery",
        "--repository",
        "Web App",
        "--pull-request-id",
        "42",
        "--content",
        "Please add a test",
    ];
    let create = run(&server, &[&create_args[..], &["--json"]].concat());
    assert_eq!(create.status, Some(0), "stderr: {}", create.stderr);
    let envelope = json(&create.stdout);
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["write_outcome"], "applied");
    assert_eq!(envelope["data"]["id"], 7);

    let human = run(&server, &create_args);
    assert_eq!(human.status, Some(0), "stderr: {}", human.stderr);
    for expected in ["Write outcome: applied", "#7", "Please add a test"] {
        assert!(
            human.stdout.contains(expected),
            "{expected}: {}",
            human.stdout
        );
    }
}

fn comment_body(id: u32, parent: u32, content: &str) -> Value {
    json!({
        "id": id,
        "parentCommentId": parent,
        "content": content,
        "commentType": "text",
        "author": {
            "id": "20000000-0000-4000-8000-000000000001",
            "displayName": "Ada"
        },
        "publishedDate": "2026-12-16T10:00:00Z",
        "isDeleted": false
    })
}

#[tokio::test]
async fn comment_commands_share_the_envelope_and_require_confirmation() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request_body(42, REPO_A)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 9,
            "status": "active",
            "isDeleted": false,
            "comments": [comment_body(1, 0, "Please add a test")]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/_apis/connectionData"))
        .and(query_param("api-version", "6.0-preview.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authenticatedUser": {
                "id": "20000000-0000-4000-8000-000000000001",
                "displayName": "Ada"
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9/comments"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(comment_body(2, 1, "Thanks")))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9/comments/1"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(comment_body(1, 0, "Updated")))
        .mount(&server)
        .await;

    let reply = run(
        &server,
        &[
            "reply-pull-request-comment",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--thread-id",
            "9",
            "--parent-comment-id",
            "1",
            "--content",
            "Thanks",
            "--json",
        ],
    );
    assert_eq!(reply.status, Some(0), "stderr: {}", reply.stderr);
    let envelope = json(&reply.stdout);
    assert_eq!(envelope["write_outcome"], "applied");
    assert_eq!(envelope["data"]["parent_comment_id"], 1);

    let update = run(
        &server,
        &[
            "update-pull-request-comment",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--thread-id",
            "9",
            "--comment-id",
            "1",
            "--content",
            "Updated",
            "--json",
        ],
    );
    assert_eq!(update.status, Some(0), "stderr: {}", update.stderr);
    let envelope = json(&update.stdout);
    assert_eq!(envelope["write_outcome"], "applied");
    assert_eq!(envelope["data"]["content"], "Updated");

    let delete = run(
        &server,
        &[
            "delete-pull-request-comment",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--thread-id",
            "9",
            "--comment-id",
            "1",
            "--json",
        ],
    );
    assert_eq!(delete.status, Some(3), "stderr: {}", delete.stderr);
    let envelope = json(&delete.stderr);
    assert_eq!(envelope["reason"], "confirmation_required");
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .all(|request| request.method != wiremock::http::Method::DELETE)
    );
}

#[tokio::test]
async fn update_thread_transitions_and_rejects_unknown_status() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request_body(42, REPO_A)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(thread_body(9, "Root")))
        .mount(&server)
        .await;
    for status in ["fixed", "active"] {
        let mut body = thread_body(9, "Root");
        body["status"] = json!(status);
        Mock::given(method("PATCH"))
            .and(path(format!(
                "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9"
            )))
            .and(query_param("api-version", "6.0"))
            .and(wiremock::matchers::body_json(json!({"status": status})))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }

    for (status, expected) in [("fixed", "fixed"), ("active", "active")] {
        let result = run(
            &server,
            &[
                "update-pull-request-thread",
                "--project",
                "Delivery",
                "--repository",
                "Web App",
                "--pull-request-id",
                "42",
                "--thread-id",
                "9",
                "--status",
                status,
                "--json",
            ],
        );
        assert_eq!(result.status, Some(0), "stderr: {}", result.stderr);
        let envelope = json(&result.stdout);
        assert_eq!(envelope["write_outcome"], "applied");
        assert_eq!(envelope["data"]["status"], expected);
    }

    let bogus = run(
        &server,
        &[
            "update-pull-request-thread",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--thread-id",
            "9",
            "--status",
            "bogus",
        ],
    );
    assert_eq!(bogus.status, Some(2));
}

#[tokio::test]
async fn revision_commands_share_the_envelope() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/commits"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{
                "commitId": OBJECT_ID,
                "author": {"name": "Ada", "date": "2026-12-16T10:00:00Z"},
                "comment": "Add login"
            }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{
                "id": 2,
                "sourceRefCommit": {"commitId": OBJECT_ID},
                "targetRefCommit": {"commitId": OBJECT_ID},
                "commonRefCommit": {"commitId": OBJECT_ID}
            }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations/2/changes"
        )))
        .and(query_param("api-version", "6.0"))
        .and(query_param("$skip", "0"))
        .and(query_param("$top", "100"))
        .and(query_param("$compareTo", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [{
                "changeTrackingId": 8,
                "changeType": "rename",
                "item": {"path": "/src/new.cs", "objectId": OBJECT_ID},
                "originalPath": "/src/old.cs"
            }],
            "nextSkip": 0,
            "nextTop": 0
        })))
        .mount(&server)
        .await;

    let commits = run(
        &server,
        &[
            "list-pull-request-commits",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--json",
        ],
    );
    assert_eq!(commits.status, Some(0), "stderr: {}", commits.stderr);
    assert_eq!(
        json(&commits.stdout)["data"]["items"][0]["commit_id"],
        OBJECT_ID
    );

    let iterations = run(
        &server,
        &[
            "list-pull-request-iterations",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--json",
        ],
    );
    assert_eq!(iterations.status, Some(0), "stderr: {}", iterations.stderr);
    assert_eq!(json(&iterations.stdout)["data"]["items"][0]["id"], 2);

    let changes_args = [
        "list-pull-request-changes",
        "--project",
        "Delivery",
        "--repository",
        "Web App",
        "--pull-request-id",
        "42",
        "--iteration",
        "2",
    ];
    let changes = run(&server, &[&changes_args[..], &["--json"]].concat());
    assert_eq!(changes.status, Some(0), "stderr: {}", changes.stderr);
    let envelope = json(&changes.stdout);
    assert_eq!(envelope["data"]["items"][0]["change_tracking_id"], 8);
    assert_eq!(envelope["data"]["items"][0]["change_type"], "rename");

    let human = run(&server, &changes_args);
    assert_eq!(human.status, Some(0), "stderr: {}", human.stderr);
    for expected in ["#8", "rename", "/src/old.cs -> /src/new.cs"] {
        assert!(
            human.stdout.contains(expected),
            "{expected}: {}",
            human.stdout
        );
    }
}

#[tokio::test]
async fn inline_thread_anchor_flags_require_all_nine_and_post_exact_context() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request_body(42, REPO_A)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 2,
            "value": [{"id": 1}, {"id": 2}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations/2/changes"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [{
                "changeTrackingId": 8,
                "changeType": "rename",
                "item": {"path": "/src/new.rs", "objectId": OBJECT_ID},
                "originalPath": "/src/old.rs"
            }],
            "nextSkip": 0,
            "nextTop": 0
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 77,
            "status": "active",
            "isDeleted": false,
            "threadContext": {
                "filePath": "/src/new.rs",
                "rightFileStart": {"line": 4, "offset": 2},
                "rightFileEnd": {"line": 4, "offset": 9}
            },
            "pullRequestThreadContext": {
                "changeTrackingId": 8,
                "iterationContext": {
                    "firstComparingIteration": 2,
                    "secondComparingIteration": 2
                }
            },
            "comments": [comment_body(1, 0, "Inline note")]
        })))
        .mount(&server)
        .await;

    // Missing --anchor-start-offset is refused locally without hitting the server.
    let partial = run(
        &server,
        &[
            "create-pull-request-thread",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--content",
            "Inline note",
            "--anchor-iteration",
            "2",
            "--anchor-compare-to",
            "0",
            "--anchor-change-tracking-id",
            "8",
            "--anchor-path",
            "/src/new.rs",
            "--anchor-side",
            "right",
            "--anchor-start-line",
            "4",
            "--anchor-end-line",
            "4",
            "--anchor-end-offset",
            "9",
            "--json",
        ],
    );
    assert_eq!(partial.status, Some(1));
    assert!(partial.stdout.is_empty(), "stdout: {}", partial.stdout);
    let partial_err = json(&partial.stderr);
    assert_eq!(partial_err["ok"], false);
    assert_eq!(partial_err["reason"], "invalid_input");
    assert_eq!(partial_err["write_outcome"], "not_applied");
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty()
    );

    let full_args = [
        "create-pull-request-thread",
        "--project",
        "Delivery",
        "--repository",
        "Web App",
        "--pull-request-id",
        "42",
        "--content",
        "Inline note",
        "--anchor-iteration",
        "2",
        "--anchor-compare-to",
        "0",
        "--anchor-change-tracking-id",
        "8",
        "--anchor-path",
        "/src/new.rs",
        "--anchor-side",
        "right",
        "--anchor-start-line",
        "4",
        "--anchor-start-offset",
        "2",
        "--anchor-end-line",
        "4",
        "--anchor-end-offset",
        "9",
    ];
    let created = run(&server, &[&full_args[..], &["--json"]].concat());
    assert_eq!(created.status, Some(0), "stderr: {}", created.stderr);
    let envelope = json(&created.stdout);
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["write_outcome"], "applied");
    assert_eq!(envelope["data"]["id"], 77);
    assert_eq!(
        envelope["data"]["thread_context"]["file_path"],
        "/src/new.rs"
    );
    assert_eq!(
        envelope["data"]["pull_request_thread_context"]["change_tracking_id"],
        8
    );

    let human = run(&server, &full_args);
    assert_eq!(human.status, Some(0), "stderr: {}", human.stderr);
    for expected in [
        "Write outcome: applied",
        "#77",
        "file: /src/new.rs",
        "right: 4:2..4:9",
    ] {
        assert!(
            human.stdout.contains(expected),
            "{expected}: {}",
            human.stdout
        );
    }
}

#[tokio::test]
async fn get_pull_request_diff_cli_prints_diff_omission_and_refusal() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    let base = "1111111111111111111111111111111111111111";
    let head = "2222222222222222222222222222222222222222";
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{
                "id": 1,
                "sourceRefCommit": {"commitId": head},
                "targetRefCommit": {"commitId": base},
                "commonRefCommit": {"commitId": base}
            }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations/1/changes"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [
                {
                    "changeTrackingId": 3,
                    "changeType": "edit",
                    "item": {"path": "/src/lib.rs", "objectId": head}
                },
                {
                    "changeTrackingId": 4,
                    "changeType": "edit",
                    "item": {"path": "/assets/icon.bin", "objectId": head}
                }
            ],
            "nextSkip": 0,
            "nextTop": 0
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/items"
        )))
        .and(query_param("api-version", "6.0"))
        .and(query_param("path", "/src/lib.rs"))
        .and(query_param("versionDescriptor.version", base))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"let a = 1;\n".to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/items"
        )))
        .and(query_param("api-version", "6.0"))
        .and(query_param("path", "/src/lib.rs"))
        .and(query_param("versionDescriptor.version", head))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"let a = 2;\n".to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/items"
        )))
        .and(query_param("api-version", "6.0"))
        .and(query_param("path", "/assets/icon.bin"))
        .and(query_param("versionDescriptor.version", base))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x00\x01".to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/items"
        )))
        .and(query_param("api-version", "6.0"))
        .and(query_param("path", "/assets/icon.bin"))
        .and(query_param("versionDescriptor.version", head))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x00\x02".to_vec()))
        .mount(&server)
        .await;

    let cli_ok = run(
        &server,
        &[
            "get-pull-request-diff",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--iteration",
            "1",
            "--change-tracking-id",
            "3",
            "--json",
        ],
    );
    assert_eq!(cli_ok.status, Some(0), "stderr: {}", cli_ok.stderr);
    let cli_json = json(&cli_ok.stdout);
    assert_eq!(cli_json["ok"], true);
    assert!(
        cli_json["data"]["unified_diff"]
            .as_str()
            .unwrap()
            .contains("-let a = 1;\n+let a = 2;\n")
    );

    let human_patch = run(
        &server,
        &[
            "get-pull-request-diff",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--iteration",
            "1",
            "--change-tracking-id",
            "3",
        ],
    );
    assert_eq!(
        human_patch.status,
        Some(0),
        "stderr: {}",
        human_patch.stderr
    );
    assert!(
        human_patch.stdout.contains("-let a = 1;\n+let a = 2;\n"),
        "{}",
        human_patch.stdout
    );

    let human_bin = run(
        &server,
        &[
            "get-pull-request-diff",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--iteration",
            "1",
            "--change-tracking-id",
            "4",
        ],
    );
    assert_eq!(human_bin.status, Some(0), "stderr: {}", human_bin.stderr);
    assert!(
        human_bin.stdout.contains("omitted: binary"),
        "{}",
        human_bin.stdout
    );

    let bad = run(
        &server,
        &[
            "get-pull-request-diff",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--iteration",
            "0",
            "--change-tracking-id",
            "3",
            "--json",
        ],
    );
    assert_eq!(bad.status, Some(1));
    assert!(bad.stdout.is_empty());
    let bad_err = json(&bad.stderr);
    assert_eq!(bad_err["ok"], false);
    assert_eq!(bad_err["reason"], "invalid_input");
}

#[tokio::test]
async fn reviewer_commands_share_the_envelope_and_confirm_remove() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    let reviewer_id = "30000000-0000-4000-8000-000000000001";
    let group_id = "40000000-0000-4000-8000-000000000001";
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request_body(42, REPO_A)))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/reviewers"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{
                "id": reviewer_id,
                "displayName": "Alice",
                "vote": 10,
                "isRequired": false,
                "votedFor": [{
                    "id": group_id,
                    "displayName": "Platform Team"
                }]
            }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/reviewers/{reviewer_id}"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let listed = run(
        &server,
        &[
            "list-pull-request-reviewers",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
        ],
    );
    assert_eq!(listed.status, Some(0), "stderr: {}", listed.stderr);
    assert!(listed.stdout.contains("Platform Team"), "{}", listed.stdout);

    let preserved = run(
        &server,
        &[
            "add-pull-request-reviewer",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--reviewer-id",
            reviewer_id,
            "--json",
        ],
    );
    assert_eq!(preserved.status, Some(0), "stderr: {}", preserved.stderr);
    let preserved_json = json(&preserved.stdout);
    assert_eq!(preserved_json["write_outcome"], "not_applied");
    assert_eq!(preserved_json["data"]["vote"], 10);

    let unconfirmed = run(
        &server,
        &[
            "remove-pull-request-reviewer",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--reviewer-id",
            reviewer_id,
            "--json",
        ],
    );
    assert_eq!(unconfirmed.status, Some(3));
    assert_eq!(json(&unconfirmed.stderr)["reason"], "confirmation_required");

    let confirmed = run(
        &server,
        &[
            "remove-pull-request-reviewer",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--reviewer-id",
            reviewer_id,
            "--confirm",
            "--json",
        ],
    );
    assert_eq!(confirmed.status, Some(0), "stderr: {}", confirmed.stderr);
    let confirmed_json = json(&confirmed.stdout);
    assert_eq!(confirmed_json["write_outcome"], "applied");
    assert_eq!(confirmed_json["data"]["removed"], true);
}

#[tokio::test]
async fn work_item_links_round_trip_and_confirm_gate() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    let artifact_id = format!("vstfs:///Git/PullRequestId/{PROJECT}%2F{REPO_A}%2F42");
    let mut pr_body = pull_request_body(42, REPO_A);
    pr_body["artifactId"] = json!(artifact_id);
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pr_body))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/wit/workitems/77")))
        .and(query_param("$expand", "relations"))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 77,
            "rev": 4,
            "fields": { "System.TeamProject": "Delivery" },
            "relations": [{
                "rel": "ArtifactLink",
                "url": format!("vstfs:///Git/PullRequestId/{PROJECT}%2F{REPO_A}%2F42"),
                "attributes": {"name": "Pull Request"}
            }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!("/{PROJECT}/_apis/wit/workitems/77")))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 77,
            "rev": 5,
            "relations": []
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/workitems"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [{ "id": "77", "url": "https://example.invalid/wit/workItems/77" }]
        })))
        .mount(&server)
        .await;

    let list_out = run(
        &server,
        &[
            "list-pull-request-work-items",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
        ],
    );
    assert_eq!(list_out.status, Some(0), "stderr: {}", list_out.stderr);
    assert!(list_out.stdout.contains("#77"), "{}", list_out.stdout);

    let duplicate_link = run(
        &server,
        &[
            "link-pull-request-work-item",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--work-item-id",
            "77",
            "--json",
        ],
    );
    assert_eq!(
        duplicate_link.status,
        Some(0),
        "stderr: {}",
        duplicate_link.stderr
    );
    let duplicate_json = json(&duplicate_link.stdout);
    assert_eq!(duplicate_json["write_outcome"], "not_applied");
    assert_eq!(duplicate_json["data"]["explicit_relation_present"], true);

    let unconfirmed = run(
        &server,
        &[
            "unlink-pull-request-work-item",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--work-item-id",
            "77",
            "--json",
        ],
    );
    assert_eq!(unconfirmed.status, Some(3));
    assert_eq!(json(&unconfirmed.stderr)["reason"], "confirmation_required");

    let unlinked = run(
        &server,
        &[
            "unlink-pull-request-work-item",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--work-item-id",
            "77",
            "--confirm",
            "--json",
        ],
    );
    assert_eq!(unlinked.status, Some(0), "stderr: {}", unlinked.stderr);
    let unlinked_json = json(&unlinked.stdout);
    assert_eq!(unlinked_json["write_outcome"], "applied");
    assert_eq!(unlinked_json["data"]["rev"], 5);
    assert_eq!(unlinked_json["data"]["explicit_relation_present"], false);
    assert_eq!(unlinked_json["data"]["git_associated"], true);
}

#[tokio::test]
async fn vote_pull_request_verifies_head_and_rejects_stale_commits() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    let caller_id = "50000000-0000-4000-8000-000000000001";
    let sha_a = "1111111111111111111111111111111111111111";
    let sha_b = "2222222222222222222222222222222222222222";
    Mock::given(method("GET"))
        .and(path("/_apis/connectionData"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authenticatedUser": { "id": caller_id }
        })))
        .mount(&server)
        .await;
    let mut pr_body = pull_request_body(42, REPO_A);
    pr_body["lastMergeSourceCommit"] = json!({ "commitId": sha_a });
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pr_body))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{ "name": "refs/heads/feature/login", "objectId": sha_a }]
        })))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/reviewers/{caller_id}"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": caller_id,
            "displayName": "Caller",
            "vote": 5,
            "isRequired": false
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/reviewers"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{
                "id": caller_id,
                "displayName": "Caller",
                "vote": 5,
                "isRequired": false
            }]
        })))
        .mount(&server)
        .await;

    let ok = run(
        &server,
        &[
            "vote-pull-request",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--vote",
            "approve_with_suggestions",
            "--expected-source-commit",
            sha_a,
            "--json",
        ],
    );
    assert_eq!(ok.status, Some(0), "stderr: {}", ok.stderr);
    let ok_json = json(&ok.stdout);
    assert_eq!(ok_json["write_outcome"], "applied");
    assert_eq!(ok_json["data"]["reviewer"]["vote"], 5);
    assert_eq!(ok_json["data"]["head_changed_after_vote"], false);

    let stale = run(
        &server,
        &[
            "vote-pull-request",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--vote",
            "approve",
            "--expected-source-commit",
            sha_b,
            "--json",
        ],
    );
    assert_eq!(stale.status, Some(1));
    assert_eq!(json(&stale.stderr)["reason"], "stale_source");
}

#[tokio::test]
async fn get_pull_request_checks_reports_readiness_and_preserves_errors() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    let src = "1111111111111111111111111111111111111111";
    let tgt = "2222222222222222222222222222222222222222";
    let mut pr_body = pull_request_body(42, REPO_A);
    pr_body["isDraft"] = json!(false);
    pr_body["mergeStatus"] = json!("succeeded");
    pr_body["lastMergeSourceCommit"] = json!({ "commitId": src });
    pr_body["lastMergeTargetCommit"] = json!({ "commitId": tgt });
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pr_body))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [
                { "name": "refs/heads/feature/login", "objectId": src },
                { "name": "refs/heads/main", "objectId": tgt }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/statuses"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [] })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .and(query_param("api-version", "6.0-preview.1"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;

    let out = run(
        &server,
        &[
            "get-pull-request-checks",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--json",
        ],
    );
    assert_eq!(out.status, Some(0), "stderr: {}", out.stderr);
    let parsed = json(&out.stdout);
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["data"]["state"], "unknown");
    assert_eq!(
        parsed["data"]["policy_evaluations_error"]["reason"],
        "access_denied"
    );
}

#[tokio::test]
async fn set_pull_request_draft_and_auto_complete_cli_parity() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wiremock::{Request, Respond};

    struct Seq {
        responses: Vec<ResponseTemplate>,
        cursor: AtomicUsize,
    }

    impl Respond for Seq {
        fn respond(&self, _request: &Request) -> ResponseTemplate {
            let idx = self.cursor.fetch_add(1, Ordering::SeqCst);
            self.responses
                .get(idx)
                .or_else(|| self.responses.last())
                .cloned()
                .unwrap_or_else(|| ResponseTemplate::new(500))
        }
    }

    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    let caller = "30000000-0000-4000-8000-000000000001";

    Mock::given(method("GET"))
        .and(path("/_apis/connectionData"))
        .and(query_param("api-version", "6.0-preview.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authenticatedUser": {
                "id": caller,
                "providerDisplayName": "Ada"
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [
                { "name": "refs/heads/feature/login", "objectId": OBJECT_ID }
            ]
        })))
        .mount(&server)
        .await;

    let draft_pr = pull_request_body(42, REPO_A);
    let mut published_pr = draft_pr.clone();
    published_pr["isDraft"] = json!(false);
    let mut armed_pr = published_pr.clone();
    armed_pr["autoCompleteSetBy"] = json!({"id": caller, "displayName": "Ada"});
    armed_pr["completionOptions"] = json!({
        "mergeStrategy": "squash",
        "deleteSourceBranch": false,
        "transitionWorkItems": false,
        "bypassPolicy": false
    });
    let mut disarmed_pr = published_pr.clone();
    disarmed_pr["autoCompleteSetBy"] = json!(null);

    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(Seq {
            responses: vec![
                ResponseTemplate::new(200).set_body_json(draft_pr.clone()),
                ResponseTemplate::new(200).set_body_json(published_pr.clone()),
                ResponseTemplate::new(200).set_body_json(armed_pr.clone()),
                ResponseTemplate::new(200).set_body_json(armed_pr.clone()),
                ResponseTemplate::new(200).set_body_json(disarmed_pr.clone()),
            ],
            cursor: AtomicUsize::new(0),
        })
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(Seq {
            responses: vec![
                ResponseTemplate::new(200).set_body_json(published_pr),
                ResponseTemplate::new(200).set_body_json(armed_pr),
                ResponseTemplate::new(200).set_body_json(disarmed_pr),
            ],
            cursor: AtomicUsize::new(0),
        })
        .mount(&server)
        .await;

    // Missing --confirm exits 3 with confirmation_required.
    let missing_confirm = run(
        &server,
        &[
            "set-pull-request-auto-complete",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--enabled",
            "true",
            "--strategy",
            "squash",
            "--expected-source-commit",
            OBJECT_ID,
            "--json",
        ],
    );
    assert_eq!(missing_confirm.status, Some(3));
    assert_eq!(
        json(&missing_confirm.stderr)["reason"],
        "confirmation_required"
    );

    // Disable rejects --strategy with exit 1.
    let bad_disable = run(
        &server,
        &[
            "set-pull-request-auto-complete",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--enabled",
            "false",
            "--strategy",
            "squash",
            "--confirm",
            "--json",
        ],
    );
    assert_eq!(bad_disable.status, Some(1));
    assert_eq!(json(&bad_disable.stderr)["reason"], "invalid_input");

    // Publish draft.
    let published = run(
        &server,
        &[
            "set-pull-request-draft",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--draft",
            "false",
            "--json",
        ],
    );
    assert_eq!(published.status, Some(0), "stderr: {}", published.stderr);
    let published_json = json(&published.stdout);
    assert_eq!(published_json["ok"], true);
    assert_eq!(published_json["write_outcome"], "applied");
    assert_eq!(published_json["data"]["is_draft"], false);

    // Enable auto-complete (human output includes future-push warning).
    let enabled = run(
        &server,
        &[
            "set-pull-request-auto-complete",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--enabled",
            "true",
            "--strategy",
            "squash",
            "--expected-source-commit",
            OBJECT_ID,
            "--confirm",
        ],
    );
    assert_eq!(enabled.status, Some(0), "stderr: {}", enabled.stderr);
    assert!(enabled.stdout.contains("PR #42 auto-complete: enabled"));
    assert!(enabled.stdout.contains("future pushes"));

    // Disable auto-complete (--json).
    let disabled = run(
        &server,
        &[
            "set-pull-request-auto-complete",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--enabled",
            "false",
            "--confirm",
            "--json",
        ],
    );
    assert_eq!(disabled.status, Some(0), "stderr: {}", disabled.stderr);
    let disabled_json = json(&disabled.stdout);
    assert_eq!(disabled_json["ok"], true);
    assert_eq!(disabled_json["data"]["enabled"], false);
    assert!(disabled_json["data"].get("auto_complete_set_by").is_none());
}

#[tokio::test]
async fn complete_pull_request_cli_parity() {
    let server = MockServer::start().await;
    project_route(&server).await;
    repositories_route(&server).await;
    let tgt = "2222222222222222222222222222222222222222";
    let mut ready_pr = pull_request_body(42, REPO_A);
    ready_pr["isDraft"] = json!(false);
    ready_pr["mergeStatus"] = json!("succeeded");
    ready_pr["lastMergeSourceCommit"] = json!({"commitId": OBJECT_ID});
    ready_pr["lastMergeTargetCommit"] = json!({"commitId": tgt});

    let mut queued_pr = ready_pr.clone();
    queued_pr["mergeStatus"] = json!("queued");

    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ready_pr))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [
                { "name": "refs/heads/feature/login", "objectId": OBJECT_ID },
                { "name": "refs/heads/main", "objectId": tgt }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/statuses"
        )))
        .and(query_param("api-version", "6.0-preview.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": []})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .and(query_param("api-version", "6.0-preview.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": []})))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(queued_pr))
        .mount(&server)
        .await;

    // Missing --confirm exits 3.
    let missing_confirm = run(
        &server,
        &[
            "complete-pull-request",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--strategy",
            "squash",
            "--expected-source-commit",
            OBJECT_ID,
            "--json",
        ],
    );
    assert_eq!(missing_confirm.status, Some(3));
    assert_eq!(
        json(&missing_confirm.stderr)["reason"],
        "confirmation_required"
    );

    // Confirmed completion returns pending state and write_outcome=applied.
    let completed = run(
        &server,
        &[
            "complete-pull-request",
            "--project",
            "Delivery",
            "--repository",
            "Web App",
            "--pull-request-id",
            "42",
            "--strategy",
            "squash",
            "--expected-source-commit",
            OBJECT_ID,
            "--merge-message",
            "Merge PR 42",
            "--confirm",
            "--json",
        ],
    );
    assert_eq!(completed.status, Some(0), "stderr: {}", completed.stderr);
    let parsed = json(&completed.stdout);
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["write_outcome"], "applied");
    assert_eq!(parsed["data"]["state"], "pending");
    assert_eq!(parsed["data"]["expected_source_commit"], OBJECT_ID);
}
