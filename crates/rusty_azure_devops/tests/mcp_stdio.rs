//! Subprocess stdio harness for the real `ado-mcp` binary.
//!
//! Every test here starts the compiled binary as a child process, wires its
//! stdin/stdout to newline-delimited JSON-RPC frames, and points it at a
//! loopback WireMock server standing in for Azure DevOps. Configuration comes
//! from the same environment variables a real client sets — the binary gets no
//! test mode, so what these tests observe is what a host observes.
//!
//! Two rules the harness enforces on every frame:
//!
//! - **stdout carries JSON-RPC only.** Logging goes to stderr in `main`; any
//!   non-JSON line on stdout fails the test with the captured stderr attached.
//! - **a rejected request never reaches the backend.** Rejection tests count
//!   the requests the loopback mock received and require zero.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use wiremock::matchers::{any, method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

/// One frame exchange must complete within this long, or the test reports the
/// child's stderr instead of hanging until the suite times out.
const FRAME_TIMEOUT: Duration = Duration::from_secs(20);

/// Every protocol revision that still has an `initialize` handshake, i.e. the
/// revisions the original SDK declares as legacy.
const LEGACY_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

/// The first revision whose lifecycle moved out of `initialize` into per-request
/// `_meta`. It can never be negotiated by `initialize`.
const MODERN_VERSION: &str = "2026-07-28";

/// The revision a client that asks `initialize` for `MODERN_VERSION` actually
/// gets: the newest one that still has a handshake.
const NEWEST_WITH_INITIALIZE: &str = "2025-11-25";

/// Expected MCP tool names, sorted.
const EXPECTED_TOOLS: &[&str] = &[
    "abandon_pull_request",
    "add_comment",
    "add_dashboard_widget",
    "add_pull_request_reviewer",
    "complete_pull_request",
    "create_dashboard",
    "create_pull_request",
    "create_pull_request_thread",
    "create_work_item",
    "delete_dashboard",
    "delete_dashboard_widget",
    "delete_pull_request_comment",
    "get_dashboard",
    "get_dashboard_widget",
    "get_pull_request",
    "get_pull_request_checks",
    "get_pull_request_diff",
    "get_pull_request_thread",
    "get_query_results",
    "get_status",
    "get_work_item",
    "get_workitem_comments",
    "link_pull_request_work_item",
    "list_branches",
    "list_dashboard_widget_types",
    "list_dashboards",
    "list_projects",
    "list_pull_request_changes",
    "list_pull_request_commits",
    "list_pull_request_iterations",
    "list_pull_request_reviewers",
    "list_pull_request_threads",
    "list_pull_request_work_items",
    "list_pull_requests",
    "list_repositories",
    "list_teams",
    "manage_work_item_link",
    "reactivate_pull_request",
    "remove_pull_request_reviewer",
    "reply_pull_request_comment",
    "search_work_items",
    "set_pull_request_auto_complete",
    "set_pull_request_draft",
    "unlink_pull_request_work_item",
    "update_dashboard",
    "update_dashboard_widget",
    "update_pull_request",
    "update_pull_request_comment",
    "update_pull_request_thread",
    "update_work_item",
    "vote_pull_request",
];

const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";

/// JSON-RPC / rmcp error codes asserted by these tests.
const INVALID_PARAMS: i64 = -32602;
const METHOD_NOT_FOUND: i64 = -32601;
const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;

static HOMES: AtomicU64 = AtomicU64::new(0);

/// A live `ado-mcp` child plus the loopback backend it talks to.
struct Harness {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr: Arc<std::sync::Mutex<String>>,
    mock: MockServer,
    home: PathBuf,
    next_id: i64,
    notifications: Vec<Value>,
}

impl Harness {
    /// Spawn the binary with an isolated config (`HOME`) and a loopback backend.
    async fn start() -> Self {
        Self::start_with(Vec::new()).await
    }

    /// Same, but specific mocks are mounted before the permissive catch-all so
    /// a test can serve one route with a real payload.
    async fn start_with(specific: Vec<Mock>) -> Self {
        Self::start_with_env(specific, &[]).await
    }

    async fn start_with_env(specific: Vec<Mock>, extra_env: &[(&str, &str)]) -> Self {
        let mock = MockServer::start().await;
        // Specific routes first: wiremock evaluates mocks in mount order.
        for route in specific {
            route.mount(&mock).await;
        }
        // A permissive backend: any request the server chooses to make is
        // answered with an empty list envelope and recorded for counting.
        Mock::given(any())
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "count": 0, "value": [] })),
            )
            .mount(&mock)
            .await;

        // Config isolation: `Config::load` reads `$HOME/.config/.../config.yaml`
        // when the env vars are absent, so the child gets a HOME nobody wrote to.
        let home = std::env::temp_dir().join(format!(
            "ado-mcp-stdio-{}-{}",
            std::process::id(),
            HOMES.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join(".config")).expect("create isolated HOME");

        let mut command = Command::new(env!("CARGO_BIN_EXE_ado-mcp"));
        command
            .env("ADO_TOKEN", "synthetic-pat-for-stdio-tests")
            .env("ADO_BASE_URL", mock.uri())
            .env("ADO_ORGANIZATION", "demo")
            .env("ADO_API_VERSION", "6.0")
            .env("ADO_DEFAULT_PROJECT", "Delivery")
            .env("ADO_MCP_LOG_LEVEL", "error")
            .env("RUST_LOG", "error")
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env_remove("ADO_CA_CERT");
        for (key, value) in extra_env {
            command.env(key, value);
        }
        command
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = command.spawn().expect("spawn ado-mcp");
        let stdin = child.stdin.take().expect("child stdin");
        let stdout = BufReader::new(child.stdout.take().expect("child stdout"));
        let mut stderr_pipe = child.stderr.take().expect("child stderr");

        // Drain stderr on a task: a full pipe buffer would stall the server
        // mid-test. Keep only the tail, which is what a failure report needs.
        let stderr_sink = Arc::new(std::sync::Mutex::new(String::new()));
        let sink = stderr_sink.clone();
        tokio::spawn(async move {
            let mut collected = String::new();
            let mut reader = BufReader::new(&mut stderr_pipe);
            let mut line = String::new();
            loop {
                match reader.read_line(&mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        collected.push_str(&line);
                        if collected.len() > 16 * 1024 {
                            let tail = collected.len() - 8 * 1024;
                            collected = collected.split_off(tail);
                        }
                        line.clear();
                    }
                }
            }
            *sink.lock().expect("stderr sink") = collected;
        });

        Self {
            child,
            stdin: Some(stdin),
            stdout,
            stderr: stderr_sink,
            mock,
            home,
            next_id: 0,
            notifications: Vec::new(),
        }
    }

    fn stderr(&self) -> String {
        self.stderr
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|e| format!("<stderr sink poisoned: {e}>"))
    }

    async fn send(&mut self, message: &Value) {
        let mut line = serde_json::to_string(message).expect("serialize frame");
        line.push('\n');
        let outcome = {
            let stdin = self.stdin.as_mut().expect("child stdin still open");
            async {
                stdin.write_all(line.as_bytes()).await?;
                stdin.flush().await
            }
            .await
        };
        if let Err(e) = outcome {
            // The stdin borrow ends above, so the stderr snapshot is legal here.
            panic!("write frame to ado-mcp: {e}\nstderr:\n{}", self.stderr());
        }
    }

    /// Read one frame. Panics if stdout carries anything but a JSON-RPC message
    /// — that is the "clean stdout" half of the baseline check.
    async fn recv(&mut self) -> Value {
        let mut line = String::new();
        let read = self.stdout.read_line(&mut line);
        let bytes = tokio::time::timeout(FRAME_TIMEOUT, read)
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for a frame from ado-mcp"))
            .unwrap_or_else(|e| panic!("read ado-mcp stdout: {e}"));
        assert!(
            bytes > 0,
            "ado-mcp closed stdout\nstderr:\n{}",
            self.stderr()
        );

        let frame = line.trim_end();
        serde_json::from_str(frame).unwrap_or_else(|e| {
            panic!(
                "stdout must carry newline-delimited JSON only ({e}): {frame:?}\nstderr:\n{}",
                self.stderr()
            )
        })
    }

    /// Send a request and read frames until the response with this id arrives.
    /// Notifications seen on the way are recorded, never swallowed silently.
    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await;
        loop {
            let frame = self.recv().await;
            if frame.get("id").and_then(Value::as_i64) == Some(id) {
                return frame;
            }
            assert!(
                frame.get("method").is_some(),
                "expected a response to id {id}, got an unrelated frame: {frame}"
            );
            self.notifications.push(frame);
        }
    }

    async fn notify(&mut self, method: &str, params: Value) {
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
            .await;
    }

    /// Complete the legacy handshake and the `notifications/initialized` step.
    async fn initialize_legacy(&mut self, version: &str) -> Value {
        let response = self.initialize(version).await;
        self.notify("notifications/initialized", json!({})).await;
        response
    }

    async fn initialize(&mut self, version: &str) -> Value {
        self.request(
            "initialize",
            json!({
                "protocolVersion": version,
                "capabilities": {},
                "clientInfo": { "name": "stdio-harness", "version": "1.0.0" }
            }),
        )
        .await
    }

    /// The complete per-request `_meta` an inline-lifecycle request must carry.
    fn modern_meta() -> Value {
        json!({
            META_PROTOCOL_VERSION: MODERN_VERSION,
            META_CLIENT_CAPABILITIES: {}
        })
    }

    /// Requests made against the loopback backend so far.
    async fn backend_calls(&self) -> usize {
        self.mock
            .received_requests()
            .await
            .map(|requests| requests.len())
            .unwrap_or(0)
    }

    /// Gracefully close the child's stdin and reap it, so a leaked server
    /// cannot outlive the test.
    async fn shutdown(mut self) {
        self.stdin.take();
        let _ = tokio::time::timeout(Duration::from_secs(10), self.child.wait()).await;
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn assert_ok<'a>(response: &'a Value, context: &str) -> &'a Value {
    assert!(
        response.get("error").is_none(),
        "{context}: unexpected error response: {response}"
    );
    &response["result"]
}

fn assert_error<'a>(response: &'a Value, code: i64, context: &str) -> &'a Value {
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("{context}: expected an error response, got: {response}"));
    assert_eq!(
        error["code"].as_i64(),
        Some(code),
        "{context}: wrong error code: {error}"
    );
    error
}

/// A legacy host negotiates its own revision, sees the complete tool surface,
/// invokes a tool and receives only JSON-RPC on stdout.
#[tokio::test]
async fn legacy_list_and_status_over_stdio() {
    let mut harness = Harness::start().await;

    let init = harness.initialize_legacy("2025-06-18").await;
    let result = assert_ok(&init, "initialize");
    assert_eq!(
        result["protocolVersion"], "2025-06-18",
        "a legacy initialize must be answered with the exact requested revision"
    );
    assert!(
        result["capabilities"]["tools"].is_object(),
        "server must advertise the tools capability: {result}"
    );
    assert!(
        result["instructions"]
            .as_str()
            .unwrap_or_default()
            .contains("Azure DevOps"),
        "instructions must identify the server: {result}"
    );

    let list = harness.request("tools/list", json!({})).await;
    let tools = assert_ok(&list, "tools/list")["tools"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("tools/list must return a tools array: {list}"));
    assert_eq!(
        tools.len(),
        EXPECTED_TOOLS.len(),
        "tool count changed: {list}"
    );

    let mut names: Vec<&str> = tools
        .iter()
        .map(|t| t["name"].as_str().expect("tool name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, EXPECTED_TOOLS, "tool names changed: {list}");

    let mut declared: Vec<_> = rusty_azure_devops::Tool::ALL
        .iter()
        .map(|t| t.as_str())
        .collect();
    declared.sort_unstable();
    assert_eq!(names, declared, "Tool::ALL differs from tools/list");

    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/schemas");
    for tool in &tools {
        let name = tool["name"].as_str().unwrap();
        for (field, suffix) in [("inputSchema", ""), ("outputSchema", "_result")] {
            // Both operations return GetWorkItemResult.
            let stem = match (name, field) {
                ("update_work_item", "outputSchema") => "get_work_item",
                _ => name,
            };
            let file = schemas.join(format!("{stem}{suffix}.schema.json"));
            let published: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            assert_eq!(
                tool[field],
                published,
                "{name} {field} differs from {}",
                file.display()
            );
        }
    }

    // Pin the complete wire descriptor, including all four effect hints.
    for tool in &tools {
        assert!(
            tool["description"].as_str().is_some_and(|d| !d.is_empty()),
            "tool {} has no description: {tool}",
            tool["name"]
        );
        assert_eq!(
            tool["inputSchema"]["type"], "object",
            "tool {} has no object input schema: {tool}",
            tool["name"]
        );
        for (name, property) in tool["inputSchema"]["properties"]
            .as_object()
            .expect("tool input properties")
        {
            assert!(
                property["description"]
                    .as_str()
                    .is_some_and(|description| !description.trim().is_empty()),
                "tool {} input {name} has no description",
                tool["name"]
            );
        }
        let mut dto_keys: Vec<&str> = tool
            .as_object()
            .expect("tool entry is an object")
            .keys()
            .map(String::as_str)
            .collect();
        dto_keys.sort_unstable();
        assert!(
            dto_keys
                == vec![
                    "annotations",
                    "description",
                    "inputSchema",
                    "name",
                    "outputSchema"
                ],
            "the tools/list read DTO changed: {tool}"
        );
    }

    // Legacy lifecycle rule: `ping` is answerable once initialized.
    let pong = harness.request("ping", json!({})).await;
    assert_ok(&pong, "ping");

    let call = harness
        .request(
            "tools/call",
            json!({ "name": "get_status", "arguments": {} }),
        )
        .await;
    let call_result = assert_ok(&call, "tools/call get_status");
    assert_ne!(
        call_result["isError"].as_bool(),
        Some(true),
        "get_status failed: {call}"
    );
    let structured = call_result["structuredContent"]
        .as_object()
        .unwrap_or_else(|| panic!("get_status must return structured content: {call}"));
    let status_tool = tools.iter().find(|t| t["name"] == "get_status").unwrap();
    assert!(jsonschema::is_valid(
        &status_tool["outputSchema"],
        &call_result["structuredContent"]
    ));
    assert_eq!(
        serde_json::from_str::<Value>(call_result["content"][0]["text"].as_str().unwrap()).unwrap(),
        call_result["structuredContent"]
    );
    assert_eq!(structured["status"], "ok");
    assert_eq!(
        structured["project_count"], 0,
        "loopback backend serves no projects"
    );
    assert_eq!(structured["default_project"], "Delivery");

    let calls = harness.backend_calls().await;
    assert!(calls > 0, "get_status must reach the loopback backend");

    harness.shutdown().await;
}

/// Every legacy revision the original SDK declares is echoed verbatim, and the
/// post-`initialized` rules hold for each of them.
#[tokio::test]
async fn every_legacy_revision_is_echoed_and_usable() {
    for version in LEGACY_VERSIONS {
        let mut harness = Harness::start().await;
        let init = harness.initialize_legacy(version).await;
        let result = assert_ok(&init, "initialize");
        assert_eq!(
            result["protocolVersion"], *version,
            "legacy revision {version} must be negotiated as requested: {init}"
        );

        // Rules checked after `notifications/initialized`: the tool surface and
        // `ping` both work, and no per-request `_meta` is required.
        let list = harness.request("tools/list", json!({})).await;
        let tools = assert_ok(&list, "tools/list")["tools"]
            .as_array()
            .cloned()
            .unwrap_or_else(|| panic!("{version}: tools/list returned no tools: {list}"));
        assert_eq!(tools.len(), EXPECTED_TOOLS.len(), "{version}: tool count");

        let pong = harness.request("ping", json!({})).await;
        assert_ok(&pong, &format!("{version}: ping"));

        harness.shutdown().await;
    }
}

/// A modern host never sends `initialize`: it opens the inline lifecycle by
/// sending `tools/list` with complete per-request `_meta`, and only then asks
/// for discovery. The same process also pins what a missing or unsupported
/// version is answered with — and that neither answer touches the backend.
#[tokio::test]
async fn modern_direct_request_over_stdio() {
    let mut harness = Harness::start().await;

    // `list` before `discover`: the first frame is a plain tools request.
    let list = harness
        .request("tools/list", json!({ "_meta": Harness::modern_meta() }))
        .await;
    let tools = assert_ok(&list, "modern tools/list")["tools"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("modern tools/list returned no tools: {list}"));
    assert_eq!(
        tools.len(),
        EXPECTED_TOOLS.len(),
        "modern tools/list must see the same surface: {list}"
    );

    // The addressable discovery method, on the session `list` just opened.
    let discover = harness
        .request(
            "server/discover",
            json!({ "_meta": Harness::modern_meta() }),
        )
        .await;
    let discover_result = assert_ok(&discover, "server/discover");
    let supported = discover_result["supportedVersions"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("discover must return supportedVersions: {discover}"));
    let supported: Vec<&str> = supported
        .iter()
        .map(|v| v.as_str().expect("version"))
        .collect();
    assert!(
        supported.contains(&MODERN_VERSION),
        "discover must advertise {MODERN_VERSION}: {discover}"
    );
    for version in LEGACY_VERSIONS {
        assert!(
            supported.contains(version),
            "discover must advertise legacy {version}: {discover}"
        );
    }
    assert!(
        discover_result["capabilities"]["tools"].is_object(),
        "discover must repeat the capabilities: {discover}"
    );

    // Missing version in modern mode: a request without `_meta` is refused
    // before dispatch, so the backend never sees it.
    let before = harness.backend_calls().await;
    let missing = harness
        .request(
            "tools/call",
            json!({
                "name": "get_status",
                "arguments": {}
            }),
        )
        .await;
    let error = assert_error(&missing, INVALID_PARAMS, "modern request without _meta");
    assert!(
        error["message"]
            .as_str()
            .unwrap_or_default()
            .contains("io.modelcontextprotocol/protocolVersion"),
        "the refusal must name the missing key: {error}"
    );
    assert_eq!(
        harness.backend_calls().await,
        before,
        "a refused request must not reach the backend"
    );

    // Explicitly unsupported version: refused with the dedicated code, and the
    // backend still sees nothing.
    let unsupported_meta = json!({
        META_PROTOCOL_VERSION: "2030-01-01",
        META_CLIENT_CAPABILITIES: {}
    });
    let unsupported = harness
        .request(
            "tools/call",
            json!({
                "name": "get_status",
                "arguments": {},
                "_meta": unsupported_meta
            }),
        )
        .await;
    let error = assert_error(
        &unsupported,
        UNSUPPORTED_PROTOCOL_VERSION,
        "unsupported version",
    );
    assert_eq!(
        error["data"]["requested"], "2030-01-01",
        "the refusal must name the requested version: {error}"
    );
    assert!(
        error["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Unsupported protocol version"),
        "the refusal must use the SDK's own wording: {error}"
    );
    assert_eq!(
        harness.backend_calls().await,
        before,
        "an unsupported version must not reach the backend"
    );

    harness.shutdown().await;
}

/// `server/discover` is answerable before `initialize` as a bootstrap probe,
/// and the connection still accepts a legacy handshake afterwards.
#[tokio::test]
async fn discover_is_addressable_over_stdio() {
    let mut harness = Harness::start().await;

    let discover = harness
        .request(
            "server/discover",
            json!({ "_meta": Harness::modern_meta() }),
        )
        .await;
    let result = assert_ok(&discover, "bootstrap discover");
    let supported = result["supportedVersions"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("discover must return supportedVersions: {discover}"));
    let supported: Vec<&str> = supported
        .iter()
        .map(|v| v.as_str().expect("version"))
        .collect();
    assert!(
        supported.contains(&NEWEST_WITH_INITIALIZE),
        "discover must advertise the newest handshake revision: {discover}"
    );

    // The probe does not consume the handshake: initialize still works.
    let init = harness.initialize_legacy("2024-11-05").await;
    let init_result = assert_ok(&init, "initialize after discover");
    assert_eq!(init_result["protocolVersion"], "2024-11-05");

    harness.shutdown().await;
}

/// A session negotiated on a legacy revision that suddenly declares the modern
/// version in request `_meta`: the answer is pinned here rather than assumed,
/// because the SDK decides it per revision.
#[tokio::test]
async fn legacy_context_with_modern_request_metadata() {
    let mut harness = Harness::start().await;
    let init = harness.initialize_legacy("2024-11-05").await;
    assert_ok(&init, "initialize");

    // Complete modern metadata on a legacy session: the request declares the
    // modern lifecycle contract, so it is validated as such.
    let complete = harness
        .request("tools/list", json!({ "_meta": Harness::modern_meta() }))
        .await;
    let result = assert_ok(&complete, "legacy session, modern _meta");
    assert_eq!(
        result["tools"].as_array().map(Vec::len),
        Some(EXPECTED_TOOLS.len()),
        "modern metadata on a legacy session must not change the tool surface: {complete}"
    );

    // Incomplete modern metadata: refused, because the modern contract needs
    // both keys even though the session itself is legacy.
    let before = harness.backend_calls().await;
    let incomplete = harness
        .request(
            "tools/call",
            json!({
                "name": "get_status",
                "arguments": {},
                "_meta": { META_PROTOCOL_VERSION: MODERN_VERSION }
            }),
        )
        .await;
    let error = assert_error(
        &incomplete,
        INVALID_PARAMS,
        "legacy session with incomplete modern _meta",
    );
    assert!(
        error["message"]
            .as_str()
            .unwrap_or_default()
            .contains(META_CLIENT_CAPABILITIES),
        "the refusal must name the missing capability key: {error}"
    );
    assert_eq!(
        harness.backend_calls().await,
        before,
        "a refused request must not reach the backend"
    );

    harness.shutdown().await;
}

const SKILL_URI: &str = "skill://azure-devops/SKILL.md";

#[tokio::test]
async fn legacy_host_can_discover_and_read_the_skill_without_the_extension() {
    let mut harness = Harness::start().await;
    let init = harness.initialize_legacy("2025-06-18").await;
    assert!(assert_ok(&init, "initialize")["capabilities"]["resources"].is_object());
    let prompts = harness.request("prompts/list", json!({})).await;
    assert_error(&prompts, METHOD_NOT_FOUND, "prompts/list");
    let templates = harness.request("resources/templates/list", json!({})).await;
    assert_eq!(
        assert_ok(&templates, "templates")["resourceTemplates"],
        json!([])
    );
    let list = harness.request("resources/list", json!({})).await;
    let entries = assert_ok(&list, "resources/list")["resources"]
        .as_array()
        .unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["uri"], SKILL_URI);
    assert_eq!(entries[0]["mimeType"], "text/markdown");
    let read = harness
        .request("resources/read", json!({"uri":SKILL_URI}))
        .await;
    let body = &assert_ok(&read, "resources/read")["contents"][0];
    assert_eq!(body["uri"], SKILL_URI);
    assert_eq!(
        body["text"].as_str().unwrap().len() as u64,
        entries[0]["size"]
    );
    let missing = harness
        .request("resources/read", json!({"uri":"file:///etc/passwd"}))
        .await;
    assert_error(&missing, -32002, "legacy missing resource");
    assert_eq!(harness.backend_calls().await, 0);
    harness.shutdown().await;
}

#[tokio::test]
async fn skill_discovery_exposes_metadata_then_one_verified_file_at_a_time() {
    let mut harness =
        Harness::start_with_env(vec![], &[("ADO_CLI_SKILLS_DIR", "/missing-cli-override")]).await;
    let meta = Harness::modern_meta();
    let discover = harness
        .request("server/discover", json!({"_meta":meta}))
        .await;
    let info = assert_ok(&discover, "discover");
    assert!(info["capabilities"]["resources"].is_object());
    assert_eq!(
        info["capabilities"]["extensions"]["io.modelcontextprotocol/skills"],
        json!({})
    );
    let instructions = info["instructions"].as_str().unwrap();
    assert!(instructions.contains(SKILL_URI));
    assert!(!instructions.contains(&rusty_azure_devops::Tool::all_names()));
    // Direct lookup works even if the client never listed the skills.
    let get = harness
        .request("skills/get", json!({"_meta":meta,"uri":SKILL_URI}))
        .await;
    let list = harness.request("skills/list", json!({"_meta":meta})).await;
    for response in [&get, &list] {
        let result = assert_ok(response, "skill metadata");
        assert_eq!(result["resultType"], "complete");
        assert!(result["ttlMs"].is_u64());
        assert!(matches!(
            result["cacheScope"].as_str(),
            Some("public" | "private")
        ));
        assert!(!result.to_string().contains("---\\n"));
    }
    let skill = &get["result"]["skill"];
    assert_eq!(list["result"]["skills"], json!([skill]));
    assert_eq!(skill["uri"], SKILL_URI);
    assert_eq!(skill["frontmatter"]["name"], "azure-devops");
    let manifest = skill["resources"].as_array().unwrap();
    let mut files = std::collections::BTreeMap::new();
    for file in manifest {
        let uri = file["uri"].as_str().unwrap();
        let reply = harness
            .request("resources/read", json!({"_meta":meta,"uri":uri}))
            .await;
        let contents = assert_ok(&reply, "resources/read")["contents"]
            .as_array()
            .unwrap();
        assert_eq!(contents.len(), 1);
        assert_eq!(contents[0]["uri"], uri);
        assert_eq!(contents[0]["mimeType"], "text/markdown");
        let text = contents[0]["text"].as_str().unwrap();
        assert_eq!(file["size"], text.len() as u64);
        let resource: rmcp::model::SkillResource = serde_json::from_value(file.clone()).unwrap();
        resource.verify(text.as_bytes()).unwrap();
        assert!(files.insert(uri, text.to_owned()).is_none());
    }
    let entry = &files[SKILL_URI];
    let frontmatter: Value = serde_yaml::from_str(entry.split("---").nth(1).unwrap()).unwrap();
    assert_eq!(frontmatter, skill["frontmatter"]);
    assert!(entry.split_whitespace().count() < 250);
    assert!(files.len() > 1);
    for (uri, body) in &files {
        assert!(!body.contains("ado-cli"));
        if *uri != SKILL_URI {
            let path = uri.strip_prefix("skill://azure-devops/").unwrap();
            assert!(entry.contains(&format!("({path})")), "unreachable {uri}");
            assert!(!entry.contains(body));
        }
    }
    for name in EXPECTED_TOOLS {
        let token = format!("`{name}`");
        assert!(
            files.values().any(|text| text.contains(&token)),
            "no workflow for {name}"
        );
    }
    for method in ["skills/list", "resources/list"] {
        let reply = harness
            .request(method, json!({"_meta":meta,"cursor":"unknown"}))
            .await;
        assert_error(&reply, INVALID_PARAMS, method);
    }
    for (method, uri) in [
        ("skills/get", "skill://unknown/SKILL.md"),
        ("resources/read", "skill://azure-devops/../core/SKILL.md"),
        (
            "resources/read",
            "skill://azure-devops/%2e%2e/core/SKILL.md",
        ),
        ("resources/read", "file:///etc/passwd"),
    ] {
        let reply = harness
            .request(method, json!({"_meta":meta,"uri":uri}))
            .await;
        assert_error(&reply, INVALID_PARAMS, method);
    }
    assert_eq!(harness.backend_calls().await, 0);
    harness.shutdown().await;
}

/// The dashboard tools publish a structured result, a structured refusal, and
/// an output schema and annotations that describe both.
///
/// The success path serves the widget catalog, which needs no project lookup;
/// the refusal path is a nil GUID, which the domain rejects before any request.
#[tokio::test]
async fn dashboard_tools_publish_structured_results_over_stdio() {
    const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
    let catalog = json!({
        "widgetTypes": [{
            "contributionId": "ms.vss-dashboards-web.QueryTile",
            "typeId": "Microsoft.VisualStudioOnline.Dashboards.QueryScalarWidget",
            "name": "Query Tile",
            "description": "Summary of a shared query",
            "isVisibleFromCatalog": true,
            "isEnabled": true,
            "allowedSizes": [{ "rowSpan": 1, "columnSpan": 1 }]
        }]
    });
    let mut harness = Harness::start_with(vec![
        Mock::given(method("GET"))
            .and(path(format!("/demo/{PROJECT}/_apis/dashboard/widgettypes")))
            .and(query_param("api-version", "6.0-preview.1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(catalog)),
    ])
    .await;

    let init = harness.initialize_legacy("2025-06-18").await;
    assert_ok(&init, "initialize");

    let call = harness
        .request(
            "tools/call",
            json!({
                "name": "list_dashboard_widget_types",
                "arguments": { "project_id": PROJECT }
            }),
        )
        .await;
    let result = assert_ok(&call, "list_dashboard_widget_types");
    assert_eq!(
        result["isError"], false,
        "a success is not an error: {result}"
    );
    let structured = &result["structuredContent"];
    assert_eq!(structured["ok"], true);
    let success_envelope = structured.clone();
    assert_eq!(structured["data"]["project_id"], PROJECT);
    assert_eq!(structured["data"]["widget_types"]["total"], 1);
    assert_eq!(
        structured["data"]["widget_types"]["items"][0]["contribution_id"],
        "ms.vss-dashboards-web.QueryTile"
    );
    let text = result["content"][0]["text"]
        .as_str()
        .expect("text content mirrors the structured result");
    let parsed: Value = serde_json::from_str(text).expect("text is JSON");
    assert_eq!(&parsed, structured, "text and structured content agree");

    // A domain refusal travels as a tool error carrying the same envelope.
    let refusal = harness
        .request(
            "tools/call",
            json!({
                "name": "list_dashboard_widget_types",
                "arguments": { "project_id": "00000000-0000-0000-0000-000000000000" }
            }),
        )
        .await;
    let result = assert_ok(&refusal, "refusal is a tool result, not a protocol error");
    assert_eq!(result["isError"], true, "a refusal sets isError: {result}");
    let structured = &result["structuredContent"];
    assert_eq!(structured["ok"], false);
    let refusal_envelope = structured.clone();
    assert_eq!(structured["reason"], "invalid_input");
    assert!(structured["hint"].is_string());
    let text = result["content"][0]["text"].as_str().expect("text content");
    let parsed: Value = serde_json::from_str(text).expect("text is JSON");
    assert_eq!(&parsed, structured);

    // The published descriptor is the contract a host reads before calling.
    let list = harness.request("tools/list", json!({})).await;
    let tools = assert_ok(&list, "tools/list")["tools"]
        .as_array()
        .cloned()
        .expect("tools array");
    let read_tool = tools
        .iter()
        .find(|tool| tool["name"] == "list_dashboard_widget_types")
        .expect("catalog tool is published");
    assert_eq!(read_tool["annotations"]["readOnlyHint"], true);
    assert_eq!(read_tool["annotations"]["destructiveHint"], false);
    assert_eq!(read_tool["annotations"]["openWorldHint"], true);
    assert!(
        read_tool["outputSchema"]["properties"]["ok"].is_object(),
        "the output schema publishes the envelope: {read_tool}"
    );
    assert!(read_tool["outputSchema"]["properties"]["data"].is_object());
    assert!(
        jsonschema::is_valid(&read_tool["outputSchema"], &success_envelope),
        "the actual success payload must satisfy the schema the host received: {success_envelope}"
    );
    assert!(
        jsonschema::is_valid(&read_tool["outputSchema"], &refusal_envelope),
        "the actual refusal payload must satisfy the schema the host received: {refusal_envelope}"
    );

    let update_tool = tools
        .iter()
        .find(|tool| tool["name"] == "update_dashboard")
        .expect("dashboard update tool is published");
    let update_base = json!({
        "scope":{"kind":"project","project_id":"10000000-0000-4000-8000-000000000001"},
        "dashboard_id":"10000000-0000-4000-8000-000000000002",
        "expected_revision":"7",
        "changes":{"description":""}
    });
    assert!(jsonschema::is_valid(
        &update_tool["inputSchema"],
        &update_base
    ));
    let mut empty_change = update_base.clone();
    empty_change["changes"] = json!({});
    assert!(!jsonschema::is_valid(
        &update_tool["inputSchema"],
        &empty_change
    ));
    let mut explicit_null = update_base;
    explicit_null["changes"] = json!({"name":null,"description":"new"});
    assert!(!jsonschema::is_valid(
        &update_tool["inputSchema"],
        &explicit_null
    ));

    let delete_tool = tools
        .iter()
        .find(|tool| tool["name"] == "delete_dashboard")
        .expect("delete tool is published");
    assert_eq!(delete_tool["annotations"]["destructiveHint"], true);
    assert_eq!(delete_tool["annotations"]["readOnlyHint"], false);
    assert_eq!(delete_tool["annotations"]["idempotentHint"], false);
}

/// The pull request discovery tools publish the shared envelope, a
/// structured refusal, and output schemas over stdio.
#[tokio::test]
async fn pull_request_tools_publish_structured_results_over_stdio() {
    const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
    const REPOSITORY: &str = "10000000-0000-4000-8000-000000000002";
    let base = "1111111111111111111111111111111111111111";
    let head = "2222222222222222222222222222222222222222";
    let mut harness = Harness::start_with(vec![
        Mock::given(method("GET"))
            .and(path("/demo/_apis/projects/Delivery"))
            .and(query_param("api-version", "6.0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": PROJECT,
                "name": "Delivery"
            }))),
        Mock::given(method("GET"))
            .and(path(format!("/demo/{PROJECT}/_apis/git/repositories")))
            .and(query_param("api-version", "6.0"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "count": 1,
                "value": [{
                    "id": REPOSITORY,
                    "name": "web",
                    "defaultBranch": "refs/heads/main",
                    "webUrl": "https://example.invalid/web",
                    "project": {"id": PROJECT, "name": "Delivery"}
                }]
            }))),
        Mock::given(method("GET"))
            .and(path(format!(
                "/demo/{PROJECT}/_apis/git/repositories/{REPOSITORY}/pullRequests/42/iterations"
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "count": 1,
                "value": [{
                    "id": 1,
                    "sourceRefCommit": {"commitId": head},
                    "targetRefCommit": {"commitId": base},
                    "commonRefCommit": {"commitId": base}
                }]
            }))),
        Mock::given(method("GET"))
            .and(path(format!(
                "/demo/{PROJECT}/_apis/git/repositories/{REPOSITORY}/pullRequests/42/iterations/1/changes"
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "changeEntries": [{
                    "changeTrackingId": 3,
                    "changeType": "edit",
                    "item": {"path": "/src/lib.rs", "objectId": head}
                }],
                "nextSkip": 0,
                "nextTop": 0
            }))),
        Mock::given(method("GET"))
            .and(path(format!(
                "/demo/{PROJECT}/_apis/git/repositories/{REPOSITORY}/items"
            )))
            .and(query_param("path", "/src/lib.rs"))
            .and(query_param("versionDescriptor.version", base))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"old\n".to_vec())),
        Mock::given(method("GET"))
            .and(path(format!(
                "/demo/{PROJECT}/_apis/git/repositories/{REPOSITORY}/items"
            )))
            .and(query_param("path", "/src/lib.rs"))
            .and(query_param("versionDescriptor.version", head))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"new\n".to_vec())),
    ])
    .await;

    let init = harness.initialize_legacy("2025-06-18").await;
    assert_ok(&init, "initialize");

    let call = harness
        .request(
            "tools/call",
            json!({
                "name": "list_repositories",
                "arguments": { "project": "Delivery" }
            }),
        )
        .await;
    let result = assert_ok(&call, "list_repositories");
    assert_eq!(
        result["isError"], false,
        "a success is not an error: {result}"
    );
    let structured = result["structuredContent"].clone();
    assert_eq!(structured["ok"], true);
    assert_eq!(structured["data"]["items"][0]["id"], REPOSITORY);
    assert_eq!(structured["data"]["items"][0]["name"], "web");
    assert_eq!(structured["data"]["next_cursor"], Value::Null);
    let text = result["content"][0]["text"]
        .as_str()
        .expect("text content mirrors the structured result");
    let parsed: Value = serde_json::from_str(text).expect("text is JSON");
    assert_eq!(parsed, structured);

    // A decoded but invalid argument travels as a structured refusal.
    let refusal = harness
        .request(
            "tools/call",
            json!({
                "name": "list_repositories",
                "arguments": { "project": "Delivery", "limit": 0 }
            }),
        )
        .await;
    let result = assert_ok(&refusal, "refusal is a tool result, not a protocol error");
    assert_eq!(result["isError"], true, "a refusal sets isError: {result}");
    let structured = result["structuredContent"].clone();
    assert_eq!(structured["ok"], false);
    assert_eq!(structured["reason"], "invalid_input");
    assert!(structured["detail"].is_string());
    assert!(structured["hint"].is_string());
    let refusal_envelope = structured.clone();

    // A create that cannot succeed locally is a structured refusal, not a
    // protocol error, and must carry its write outcome.
    let create_refusal = harness
        .request(
            "tools/call",
            json!({
                "name": "create_pull_request",
                "arguments": {
                    "project": "Delivery",
                    "repository": "web",
                    "source": "main",
                    "target": "refs/heads/main",
                    "title": "Change"
                }
            }),
        )
        .await;
    let result = assert_ok(&create_refusal, "create refusal is a tool result");
    assert_eq!(result["isError"], true, "a refusal sets isError: {result}");
    let structured = result["structuredContent"].clone();
    assert_eq!(structured["ok"], false);
    assert_eq!(structured["reason"], "invalid_input");
    assert_eq!(structured["write_outcome"], "not_applied");
    assert!(structured["detail"].is_string());
    assert!(structured["hint"].is_string());

    let list = harness.request("tools/list", json!({})).await;
    let tools = assert_ok(&list, "tools/list")["tools"]
        .as_array()
        .cloned()
        .expect("tools array");
    for (name, expected_read_only, expected_destructive) in [
        ("list_repositories", true, false),
        ("list_branches", true, false),
        ("list_pull_requests", true, false),
        ("get_pull_request", true, false),
        ("create_pull_request", false, false),
        ("update_pull_request", false, true),
        ("abandon_pull_request", false, true),
        ("reactivate_pull_request", false, true),
        ("list_pull_request_threads", true, false),
        ("get_pull_request_thread", true, false),
        ("create_pull_request_thread", false, false),
        ("reply_pull_request_comment", false, false),
        ("update_pull_request_comment", false, true),
        ("delete_pull_request_comment", false, true),
        ("update_pull_request_thread", false, true),
        ("list_pull_request_changes", true, false),
        ("list_pull_request_commits", true, false),
        ("list_pull_request_iterations", true, false),
        ("get_pull_request_diff", true, false),
        ("list_pull_request_reviewers", true, false),
        ("add_pull_request_reviewer", false, false),
        ("remove_pull_request_reviewer", false, true),
        ("vote_pull_request", false, true),
        ("list_pull_request_work_items", true, false),
        ("link_pull_request_work_item", false, false),
        ("unlink_pull_request_work_item", false, true),
        ("get_pull_request_checks", true, false),
        ("set_pull_request_draft", false, true),
        ("set_pull_request_auto_complete", false, true),
        ("complete_pull_request", false, true),
    ] {
        let descriptor = tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} missing from tools/list"));
        assert_eq!(
            descriptor["annotations"]["readOnlyHint"], expected_read_only,
            "{name}: readOnlyHint"
        );
        assert_eq!(
            descriptor["annotations"]["destructiveHint"], expected_destructive,
            "{name}: destructiveHint"
        );
        if name == "create_pull_request" {
            assert_eq!(
                descriptor["annotations"]["idempotentHint"], false,
                "a create is not idempotent"
            );
        }
        if name == "update_pull_request" {
            assert_eq!(
                descriptor["annotations"]["idempotentHint"], true,
                "an update is idempotent"
            );
        }
        if name == "abandon_pull_request" {
            assert_eq!(
                descriptor["annotations"]["destructiveHint"], true,
                "abandoning is destructive"
            );
        }
        if name == "reactivate_pull_request" {
            assert_eq!(
                descriptor["annotations"]["destructiveHint"], true,
                "reactivating changes existing PR state"
            );
        }
        if name == "create_pull_request_thread" {
            assert_eq!(
                descriptor["annotations"]["idempotentHint"], false,
                "a new thread is not idempotent"
            );
            assert!(
                !jsonschema::is_valid(
                    &descriptor["inputSchema"],
                    &json!({
                        "project": "Delivery",
                        "repository": "web",
                        "pull_request_id": 42,
                        "content": "Inline",
                        "anchor": {
                            "iteration": 1,
                            "compare_to": 0,
                            "change_tracking_id": 1,
                            "path": "/a.rs",
                            "side": "right",
                            "start_line": 1,
                            "end_line": 1,
                            "end_offset": 2
                        }
                    })
                ),
                "create_pull_request_thread inputSchema must reject missing anchor.start_offset"
            );
        }
        if name == "update_pull_request_comment"
            || name == "update_pull_request_thread"
            || name == "add_pull_request_reviewer"
            || name == "vote_pull_request"
            || name == "link_pull_request_work_item"
        {
            assert_eq!(
                descriptor["annotations"]["idempotentHint"], true,
                "{name} is idempotent"
            );
        }
        if name == "reply_pull_request_comment"
            || name == "delete_pull_request_comment"
            || name == "remove_pull_request_reviewer"
            || name == "unlink_pull_request_work_item"
        {
            assert_eq!(
                descriptor["annotations"]["idempotentHint"], false,
                "{name} is not idempotent"
            );
        }
        let tool = descriptor;
        assert!(
            jsonschema::is_valid(&tool["outputSchema"], &refusal_envelope),
            "{name}: the refusal payload must satisfy the schema the host received"
        );
    }
    let repositories_tool = tools
        .iter()
        .find(|tool| tool["name"] == "list_repositories")
        .expect("list_repositories is published");
    let mut explicit_null = json!({"project": "Delivery", "limit": null});
    assert!(
        !jsonschema::is_valid(&repositories_tool["inputSchema"], &explicit_null),
        "omitted optionals are valid, explicit null is not"
    );
    explicit_null["limit"] = json!(50);
    assert!(jsonschema::is_valid(
        &repositories_tool["inputSchema"],
        &explicit_null
    ));
    assert!(!jsonschema::is_valid(
        &repositories_tool["inputSchema"],
        &json!({"project": "Delivery", "unknown": true})
    ));

    let requests = harness.mock.received_requests().await.unwrap_or_default();
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.url.path().contains("repositories"))
            .count(),
        1,
        "a refused input must not reach the backend"
    );

    let diff_call = harness
        .request(
            "tools/call",
            json!({
                "name": "get_pull_request_diff",
                "arguments": {
                    "project": "Delivery",
                    "repository": "web",
                    "pull_request_id": 42,
                    "iteration": 1,
                    "change_tracking_id": 3
                }
            }),
        )
        .await;
    let diff_result = assert_ok(&diff_call, "get_pull_request_diff");
    assert_eq!(diff_result["isError"], false, "{diff_result}");
    assert_eq!(diff_result["structuredContent"]["ok"], true);
    assert!(
        diff_result["structuredContent"]["data"]["unified_diff"]
            .as_str()
            .unwrap()
            .contains("-old\n+new\n")
    );

    harness.shutdown().await;
}

#[tokio::test]
async fn malformed_dashboard_arguments_use_the_structured_tool_error() {
    let mut harness = Harness::start().await;
    let init = harness.initialize_legacy("2025-06-18").await;
    assert_ok(&init, "initialize");

    let refusal = harness
        .request(
            "tools/call",
            json!({
                "name": "list_dashboard_widget_types",
                "arguments": { "project_id": 17 }
            }),
        )
        .await;
    let result = assert_ok(&refusal, "typed input errors are dashboard tool results");
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"]["ok"], false);
    assert_eq!(result["structuredContent"]["reason"], "invalid_input");
    assert!(result["structuredContent"]["detail"].is_string());

    let mixed_null = harness
        .request(
            "tools/call",
            json!({
                "name": "update_dashboard",
                "arguments": {
                    "scope": {"kind":"project", "project_id":"10000000-0000-4000-8000-000000000001"},
                    "dashboard_id":"10000000-0000-4000-8000-000000000002",
                    "expected_revision":"7",
                    "changes":{"name":null,"description":"new"}
                }
            }),
        )
        .await;
    let result = assert_ok(
        &mixed_null,
        "null must not silently become an omitted change",
    );
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"]["reason"], "invalid_input");

    let clear_settings = harness
        .request(
            "tools/call",
            json!({
                "name": "update_dashboard_widget",
                "arguments": {
                    "scope":{"kind":"project", "project_id":"10000000-0000-4000-8000-000000000001"},
                    "dashboard_id":"10000000-0000-4000-8000-000000000002",
                    "widget_id":"10000000-0000-4000-8000-000000000003",
                    "expected_revision":"3",
                    "changes":{"configuration":{"mode":"opaque", "settings":null}}
                }
            }),
        )
        .await;
    let result = assert_ok(&clear_settings, "clearing settings is a classified refusal");
    assert_eq!(result["isError"], true);
    assert_eq!(
        result["structuredContent"]["reason"],
        "unsupported_configuration"
    );

    let incomplete_add_configuration = harness
        .request(
            "tools/call",
            json!({
                "name": "add_dashboard_widget",
                "arguments": {
                    "scope":{"kind":"project", "project_id":"10000000-0000-4000-8000-000000000001"},
                    "dashboard_id":"10000000-0000-4000-8000-000000000002",
                    "contribution_id":"ms.example.Tile",
                    "name":"Query",
                    "position":{"row":0,"column":0},
                    "size":{"rows":1,"columns":1},
                    "configuration":{"mode":"opaque"}
                }
            }),
        )
        .await;
    let result = assert_ok(
        &incomplete_add_configuration,
        "adding opaque settings requires the payload before any remote read",
    );
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"]["reason"], "invalid_input");

    let oversized_settings = harness
        .request(
            "tools/call",
            json!({
                "name": "add_dashboard_widget",
                "arguments": {
                    "scope":{"kind":"project", "project_id":"10000000-0000-4000-8000-000000000001"},
                    "dashboard_id":"10000000-0000-4000-8000-000000000002",
                    "contribution_id":"ms.example.Tile",
                    "name":"Query",
                    "position":{"row":0,"column":0},
                    "size":{"rows":1,"columns":1},
                    "configuration":{"mode":"opaque", "settings":"é".repeat(32_769)}
                }
            }),
        )
        .await;
    let result = assert_ok(&oversized_settings, "settings are bounded in UTF-8 bytes");
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"]["reason"], "invalid_input");

    let unknown_tool = harness
        .request(
            "tools/call",
            json!({
                "name": "dashboard_widget_warp_drive",
                "arguments": {}
            }),
        )
        .await;
    assert_error(&unknown_tool, INVALID_PARAMS, "unknown tool name");

    let requests = harness.mock.received_requests().await.unwrap_or_default();
    assert!(requests.is_empty(), "invalid input must not reach Azure");
    harness.shutdown().await;
}

/// A stateful loopback Azure endpoint exercises the real tool router and
/// operation stack for a complete dashboard lifecycle in both protocol eras.
#[tokio::test]
async fn dashboard_crud_runs_over_legacy_and_modern_stdio() {
    const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
    const DASHBOARD: &str = "10000000-0000-4000-8000-000000000002";
    let base_path = format!("/demo/{PROJECT}/_apis/dashboard/dashboards");

    for modern in [false, true] {
        let collection_path = base_path.clone();
        let dashboard_state = Arc::new(std::sync::Mutex::new(None::<Value>));
        let responder_state = dashboard_state.clone();
        let dashboard_route = Mock::given(path_regex(format!("^{base_path}(?:/{DASHBOARD})?$")))
            .respond_with(move |request: &Request| {
                let mut state = responder_state.lock().expect("dashboard state");
                match (
                    request.method.as_str(),
                    request.url.path() == collection_path,
                ) {
                    ("POST", true) => {
                        let input: Value =
                            serde_json::from_slice(&request.body).expect("create request is JSON");
                        let dashboard = json!({
                            "id": DASHBOARD,
                            "name": input["name"],
                            "description": input.get("description"),
                            "eTag": "7",
                            "dashboardScope": "project",
                            "refreshInterval": input["refreshInterval"],
                            "groupId": "00000000-0000-0000-0000-000000000000",
                            "widgets": []
                        });
                        *state = Some(dashboard.clone());
                        ResponseTemplate::new(200).set_body_json(dashboard)
                    }
                    ("GET", false) => match state.as_ref() {
                        Some(dashboard) => ResponseTemplate::new(200).set_body_json(dashboard),
                        None => ResponseTemplate::new(404),
                    },
                    ("PUT", false) => {
                        let input: Value =
                            serde_json::from_slice(&request.body).expect("replace request is JSON");
                        let Some(dashboard) = state.as_mut() else {
                            return ResponseTemplate::new(404);
                        };
                        dashboard["name"] = input["name"].clone();
                        dashboard["description"] = input["description"].clone();
                        dashboard["refreshInterval"] = input["refreshInterval"].clone();
                        dashboard["eTag"] = json!("8");
                        ResponseTemplate::new(200).set_body_json(dashboard)
                    }
                    ("DELETE", false) => {
                        if state.take().is_some() {
                            ResponseTemplate::new(204)
                        } else {
                            ResponseTemplate::new(404)
                        }
                    }
                    _ => ResponseTemplate::new(405),
                }
            });
        let mut harness = Harness::start_with(vec![dashboard_route]).await;

        if modern {
            let list = harness
                .request("tools/list", json!({ "_meta": Harness::modern_meta() }))
                .await;
            assert_ok(&list, "modern tools/list before dashboard calls");
        } else {
            let init = harness.initialize_legacy("2025-06-18").await;
            assert_ok(&init, "legacy initialize before dashboard calls");
        }

        let call_tool = |name: &'static str, arguments: Value, modern: bool| {
            let mut params = json!({ "name": name, "arguments": arguments });
            if modern {
                params["_meta"] = Harness::modern_meta();
            }
            params
        };

        let create = harness
            .request(
                "tools/call",
                call_tool(
                    "create_dashboard",
                    json!({
                        "scope": { "kind": "project", "project_id": PROJECT },
                        "name": "Release sync",
                        "description": "Initial dashboard",
                        "refresh_enabled": false
                    }),
                    modern,
                ),
            )
            .await;
        let create_result = assert_ok(&create, "create_dashboard");
        assert_eq!(create_result["structuredContent"]["ok"], true);
        assert_eq!(
            create_result["structuredContent"]["data"]["dashboard"]["dashboard_id"],
            DASHBOARD
        );
        assert_eq!(
            create_result["structuredContent"]["data"]["dashboard"]["revision"],
            "7"
        );

        let scope = json!({ "kind": "project", "project_id": PROJECT });
        let get = harness
            .request(
                "tools/call",
                call_tool(
                    "get_dashboard",
                    json!({ "scope": scope, "dashboard_id": DASHBOARD }),
                    modern,
                ),
            )
            .await;
        let get_result = assert_ok(&get, "get_dashboard before update");
        let dashboard = &get_result["structuredContent"]["data"]["dashboard"];
        assert_eq!(dashboard["revision"], "7");
        dashboard["delete_revision"]
            .as_str()
            .expect("get_dashboard publishes a delete snapshot token");

        let update = harness
            .request(
                "tools/call",
                call_tool(
                    "update_dashboard",
                    json!({
                        "scope": { "kind": "project", "project_id": PROJECT },
                        "dashboard_id": DASHBOARD,
                        "expected_revision": "7",
                        "changes": { "name": "Release overview" }
                    }),
                    modern,
                ),
            )
            .await;
        let update_result = assert_ok(&update, "update_dashboard");
        assert_eq!(update_result["structuredContent"]["ok"], true);
        assert_eq!(update_result["structuredContent"]["data"]["changed"], true);
        assert_eq!(
            update_result["structuredContent"]["data"]["dashboard"]["name"],
            "Release overview"
        );
        assert_eq!(
            update_result["structuredContent"]["data"]["dashboard"]["revision"],
            "8"
        );

        let get_after_update = harness
            .request(
                "tools/call",
                call_tool(
                    "get_dashboard",
                    json!({ "scope": { "kind": "project", "project_id": PROJECT }, "dashboard_id": DASHBOARD }),
                    modern,
                ),
            )
            .await;
        let delete_revision =
            assert_ok(&get_after_update, "get_dashboard after update")["structuredContent"]["data"]
                ["dashboard"]["delete_revision"]
                .as_str()
                .expect("updated dashboard has a delete snapshot token")
                .to_string();

        let delete = harness
            .request(
                "tools/call",
                call_tool(
                    "delete_dashboard",
                    json!({
                        "scope": { "kind": "project", "project_id": PROJECT },
                        "dashboard_id": DASHBOARD,
                        "expected_delete_revision": delete_revision,
                        "confirm_name": "Release overview"
                    }),
                    modern,
                ),
            )
            .await;
        let delete_result = assert_ok(&delete, "delete_dashboard");
        assert_eq!(delete_result["structuredContent"]["ok"], true);
        assert_eq!(delete_result["structuredContent"]["data"]["deleted"], true);
        assert_eq!(
            delete_result["structuredContent"]["data"]["name"],
            "Release overview"
        );

        let requests = harness.mock.received_requests().await.unwrap_or_default();
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.method == "POST")
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.method == "PUT")
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.method == "DELETE")
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.method == "GET")
                .count(),
            4,
            "pre-update read, update precondition, post-update read, and delete snapshot must reach Azure"
        );

        harness.shutdown().await;
    }
}

#[tokio::test]
async fn unsupported_git_profile_keeps_all_51_tools_discoverable_and_original_tools_working() {
    let mut harness = Harness::start_with_env(Vec::new(), &[("ADO_API_VERSION", "5.0")]).await;
    let init = harness.initialize_legacy("2025-06-18").await;
    assert_ok(&init, "initialize");

    let list = harness.request("tools/list", json!({})).await;
    let result = assert_ok(&list, "tools/list");
    let tools = result["tools"].as_array().expect("tools array");
    assert_eq!(
        tools.len(),
        51,
        "all 21 original + 30 PR tools stay discoverable"
    );
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    for original in [
        "get_status",
        "list_projects",
        "get_work_item",
        "create_work_item",
        "update_work_item",
        "manage_work_item_link",
        "search_work_items",
        "get_workitem_comments",
        "get_query_results",
        "add_comment",
        "list_teams",
        "list_dashboards",
        "get_dashboard",
        "create_dashboard",
        "update_dashboard",
        "delete_dashboard",
        "list_dashboard_widget_types",
        "get_dashboard_widget",
        "add_dashboard_widget",
        "update_dashboard_widget",
        "delete_dashboard_widget",
    ] {
        assert!(
            names.contains(&original),
            "missing original tool {original}"
        );
    }

    let pr_err = harness
        .request(
            "tools/call",
            json!({
                "name": "list_repositories",
                "arguments": { "project": "Delivery" }
            }),
        )
        .await;
    let pr_result = assert_ok(&pr_err, "list_repositories");
    assert_eq!(pr_result["isError"], true);
    assert_eq!(
        pr_result["structuredContent"]["reason"],
        "unsupported_api_version"
    );

    harness.shutdown().await;
}

#[tokio::test]
async fn search_rejects_unsupported_filters_instead_of_reporting_no_matches() {
    let mut harness = Harness::start().await;
    harness.initialize_legacy("2025-06-18").await;
    let response = harness
        .request(
            "tools/call",
            json!({
                "name": "search_work_items",
                "arguments": {"project": "Delivery", "filters": {"System.State": "Active"}}
            }),
        )
        .await;
    let result = assert_ok(&response, "search filter refusal");
    assert_eq!(result["isError"], true, "{response}");
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("filters")
    );
    assert_eq!(harness.backend_calls().await, 0);
    harness.shutdown().await;
}

fn work_item_cli(server: &MockServer) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ado-cli"));
    command
        .env_clear()
        .env("ADO_BASE_URL", server.uri())
        .env("ADO_TOKEN", "synthetic-pat")
        .env("ADO_DEFAULT_PROJECT", "Delivery")
        .kill_on_drop(true);
    command
}

#[tokio::test]
async fn ambiguous_create_gives_cli_callers_reconciliation_guidance() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503).set_body_string("private server detail"))
        .expect(1)
        .mount(&server)
        .await;
    let output = work_item_cli(&server)
        .arg("--json")
        .args([
            "create-work-item",
            "--project",
            "Delivery",
            "--type",
            "Task",
            "--title",
            "Test",
        ])
        .output()
        .await
        .unwrap();
    let message = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(
        message.contains("write outcome unknown") && message.contains("before retrying"),
        "{message}"
    );
    assert!(!message.contains("private server detail"));
}

#[tokio::test]
async fn detailed_search_formats_relations_consistently_in_cli_and_mcp() {
    let url = "https://example.test/_apis/wit/workItems/43";
    let mut harness = Harness::start_with(vec![
        Mock::given(method("POST")).and(path_regex("/wiql$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"workItems":[{"id":42}]}))),
        Mock::given(method("POST")).and(path_regex("/workitemsbatch$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "count":1, "value":[{"id":42,"url":"https://example.test/_apis/wit/workItems/42","rev":7,"fields":{"System.Title":"Sample"},
                "relations":[{"rel":"System.LinkTypes.Related","url":url,"attributes":{}}]}]
            }))),
    ]).await;
    harness.initialize_legacy(NEWEST_WITH_INITIALIZE).await;
    let wiql = "SELECT [System.Id] FROM WorkItems";
    for (format, expected) in [("ids", "43"), ("urls", url)] {
        let response = harness.request("tools/call", json!({
            "name":"search_work_items",
            "arguments":{"project":"Delivery","wiql":wiql,"details":true,"relations_format":format}
        })).await;
        let result = &assert_ok(&response, "search")["structuredContent"];
        assert_eq!(
            result["details"][0]["relations"][0]["url"], expected,
            "{response}"
        );
        let args = [
            "search",
            "Delivery",
            "--wiql",
            wiql,
            "--details",
            "--format",
            format,
        ];
        let human = work_item_cli(&harness.mock)
            .args(args)
            .output()
            .await
            .unwrap();
        assert!(human.status.success());
        let text = String::from_utf8(human.stdout).unwrap();
        assert!(
            text.contains(&format!("System.LinkTypes.Related -> {expected}")),
            "{text}"
        );
        let output = work_item_cli(&harness.mock)
            .arg("--json")
            .args(args)
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            &serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            result
        );
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn explicit_comments_reuse_the_thread_returned_by_all_expansion() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path_regex("/workitems/42$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42, "fields":{}, "url":"https://example.test/workItems/42"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex("/comments$"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"comments":[{"id":1,"text":"hello"}]})),
        )
        .mount(&server)
        .await;
    let output = work_item_cli(&server)
        .arg("--json")
        .env(
            "ADO_BASE_URL",
            format!("{}/tfs/DefaultCollection", server.uri()),
        )
        .args(["get-work-item", "42", "--expand", "All", "--comments"])
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let item: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(item["comments"][0]["text"], "hello");
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn tool_hints_describe_external_reads_and_write_effects() {
    let mut harness = Harness::start().await;
    let list = harness
        .request("tools/list", json!({"_meta":Harness::modern_meta()}))
        .await;
    let tools = assert_ok(&list, "tools/list")["tools"].as_array().unwrap();
    let mut mismatches = vec![];
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        let read =
            name.starts_with("get_") || name.starts_with("list_") || name == "search_work_items";
        let additive = matches!(
            name,
            "create_work_item"
                | "add_comment"
                | "create_dashboard"
                | "add_dashboard_widget"
                | "create_pull_request"
                | "create_pull_request_thread"
                | "reply_pull_request_comment"
                | "add_pull_request_reviewer"
                | "link_pull_request_work_item"
        );
        let repeatable = read
            || matches!(
                name,
                "add_pull_request_reviewer"
                    | "link_pull_request_work_item"
                    | "abandon_pull_request"
                    | "reactivate_pull_request"
                    | "set_pull_request_draft"
                    | "set_pull_request_auto_complete"
                    | "update_pull_request"
                    | "update_pull_request_comment"
                    | "update_pull_request_thread"
                    | "vote_pull_request"
            );
        let hints = &tool["annotations"];
        if hints["readOnlyHint"] != read
            || hints["destructiveHint"] != (!read && !additive)
            || hints["idempotentHint"] != repeatable
            || hints["openWorldHint"] != true
        {
            mismatches.push(name);
        }
    }
    assert!(
        mismatches.is_empty(),
        "incorrect or absent tool hints: {mismatches:?}"
    );
    harness.shutdown().await;
}

#[tokio::test]
async fn definitions_and_dispatch_agree_on_required_inputs_and_typos() {
    let mut harness = Harness::start().await;
    harness.initialize_legacy(NEWEST_WITH_INITIALIZE).await;
    let list = harness.request("tools/list", json!({})).await;
    let tools = assert_ok(&list, "tools/list")["tools"].as_array().unwrap();
    let schema = |name: &str| &tools.iter().find(|t| t["name"] == name).unwrap()["inputSchema"];
    let mut failures = vec![];
    for (name, args) in [
        ("get_work_item", json!({})),
        ("get_work_item", json!({"id":null})),
        (
            "create_work_item",
            json!({"project":"Demo","type":"Bug","fields":{}}),
        ),
        (
            "create_work_item",
            json!({"project":"Demo","type":"Task","fields":{"System.Title":null}}),
        ),
        ("get_query_results", json!({"project":"Demo"})),
        ("get_query_results", json!({"url":null})),
        ("update_work_item", json!({"id":42})),
        ("update_work_item", json!({"id":42,"tags":null})),
        ("update_work_item", json!({"id":42,"patch":{}})),
        (
            "update_work_item",
            json!({"id":42,"tags":"new","expectedRev":4}),
        ),
        (
            "manage_work_item_link",
            json!({"source_id":42,"action":"add","target":43,"link_typ":"Related"}),
        ),
        (
            "add_comment",
            json!({"id":42,"text":"Hello","unexpected":true}),
        ),
    ] {
        if jsonschema::is_valid(schema(name), &args) {
            failures.push(format!("schema accepted {name} {args}"));
        }
        let before = harness.backend_calls().await;
        let call = harness
            .request("tools/call", json!({"name":name,"arguments":args}))
            .await;
        if assert_ok(&call, name)["isError"] != true || harness.backend_calls().await != before {
            failures.push(format!("unexpected dispatch for {name} {args}"));
        }
    }
    for (name, args) in [
        (
            "create_work_item",
            json!({"project":"Demo","type":"Bug","fields":{"System.Title":"Example","Custom.Priority":1},"comments":[{"author":"alice","text":"note"}]}),
        ),
        ("update_work_item", json!({"id":42,"tags":""})),
        (
            "update_work_item",
            json!({"id":42,"patch":[{"op":"remove","path":"/relations/0"}]}),
        ),
        (
            "get_query_results",
            json!({"project":"Demo","query_id":"0bed75ed-424b-46bb-87d0-99930d2bf953"}),
        ),
        (
            "get_query_results",
            json!({"url":"https://example.org/Demo/_queries/query/0bed75ed-424b-46bb-87d0-99930d2bf953"}),
        ),
        (
            "manage_work_item_link",
            json!({"source_id":42,"action":"add","target":43,"comment":"Related"}),
        ),
    ] {
        assert!(jsonschema::is_valid(schema(name), &args), "{name} {args}");
    }
    for t in tools {
        if t["inputSchema"]["additionalProperties"] != false {
            failures.push(format!("{} accepts unknown keys", t["name"]));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    harness.shutdown().await;
}

#[tokio::test]
async fn descriptions_route_similar_operations_and_explain_write_recovery() {
    let mut harness = Harness::start().await;
    let list = harness
        .request("tools/list", json!({"_meta":Harness::modern_meta()}))
        .await;
    let tools = assert_ok(&list, "tools/list")["tools"].as_array().unwrap();
    for (name, terms) in [
        ("search_work_items", ["WIQL", "get_query_results"]),
        ("get_query_results", ["saved query", "search_work_items"]),
        ("create_work_item", ["System.Title", "search_work_items"]),
        ("update_work_item", ["expected_rev", "get_work_item"]),
        ("add_comment", ["get_workitem_comments", "System.History"]),
        (
            "get_workitem_comments",
            ["work item", "list_pull_request_threads"],
        ),
    ] {
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        for term in terms {
            assert!(
                tool["description"].as_str().unwrap().contains(term),
                "{name} lacks {term}"
            );
        }
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn hosts_see_the_installed_server_identity_on_both_lifecycles() {
    let mut legacy = Harness::start().await;
    let init = legacy.initialize_legacy(NEWEST_WITH_INITIALIZE).await;
    let mut modern = Harness::start().await;
    let discover = modern
        .request("server/discover", json!({"_meta":Harness::modern_meta()}))
        .await;
    for info in [
        &assert_ok(&init, "initialize")["serverInfo"],
        &assert_ok(&discover, "discover")["_meta"]["io.modelcontextprotocol/serverInfo"],
    ] {
        assert_eq!(info["name"], "ado-mcp");
        assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    }
    legacy.shutdown().await;
    modern.shutdown().await;
}

#[tokio::test]
async fn tool_failures_have_schema_valid_structured_and_text_results() {
    let mut harness = Harness::start_with_env(
        vec![
            Mock::given(method("PATCH"))
                .respond_with(ResponseTemplate::new(412).set_body_string("private upstream body")),
            Mock::given(method("POST"))
                .respond_with(ResponseTemplate::new(503).set_body_string("private upstream body")),
        ],
        &[],
    )
    .await;
    let meta = Harness::modern_meta();
    let list = harness.request("tools/list", json!({"_meta":meta})).await;
    let tools = assert_ok(&list, "tools/list")["tools"].as_array().unwrap();
    let unknown = harness
        .request(
            "tools/call",
            json!({"_meta":meta,"name":"unknown","arguments":{}}),
        )
        .await;
    assert_error(&unknown, INVALID_PARAMS, "unknown tool");
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        let reply = harness
            .request(
                "tools/call",
                json!({"_meta":meta,"name":name,"arguments":{"unexpected_argument":true}}),
            )
            .await;
        let result = assert_ok(&reply, name);
        assert_eq!(result["isError"], true, "{name}");
        let data = &result["structuredContent"];
        assert_eq!(data["reason"], "invalid_input", "{name}: {result}");
        assert!(
            jsonschema::is_valid(&tool["outputSchema"], data),
            "{name}: {result}"
        );
        assert_eq!(
            serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap(),
            *data
        );
    }
    assert_eq!(harness.backend_calls().await, 0);
    for (name, args, reason) in [
        (
            "update_work_item",
            json!({"id":42,"tags":"new","expected_rev":1}),
            "revision_conflict",
        ),
        (
            "create_work_item",
            json!({"project":"Delivery","type":"Task","fields":{"System.Title":"Test"}}),
            "write_outcome_unknown",
        ),
    ] {
        let reply = harness
            .request(
                "tools/call",
                json!({"_meta":meta,"name":name,"arguments":args}),
            )
            .await;
        let result = assert_ok(&reply, name);
        assert_eq!(result["isError"], true);
        let data = &result["structuredContent"];
        assert_eq!(data["reason"], reason, "{result}");
        assert!(data["hint"].is_string());
        assert!(!result.to_string().contains("private upstream body"));
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        assert!(jsonschema::is_valid(&tool["outputSchema"], data));
    }
    assert_eq!(harness.backend_calls().await, 2);
    harness.shutdown().await;
}

#[tokio::test]
async fn failed_follow_up_comment_preserves_created_id_and_stops_the_sequence() {
    let mut harness=Harness::start_with(vec![
        Mock::given(method("POST")).and(path_regex("/comments$"))
            .respond_with(ResponseTemplate::new(503).set_body_string("private failure")),
        Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"rev":1,"fields":{"System.Title":"Test"},"url":"https://example.test/workItems/42"
        }))),
    ]).await;
    harness.initialize_legacy(NEWEST_WITH_INITIALIZE).await;
    let reply=harness.request("tools/call",json!({
        "name":"create_work_item",
        "arguments":{"project":"Delivery","type":"Task","fields":{"System.Title":"Test"},"comments":[{"text":"first"},{"text":"second"}]}
    })).await;
    let result = assert_ok(&reply, "create followed by failed comment");
    assert_eq!(result["isError"], true, "{result}");
    let failure = &result["structuredContent"];
    assert_eq!(failure["reason"], "comment_unconfirmed", "{failure}");
    assert_eq!(failure["work_item_id"], 42);
    assert!(failure["detail"].as_str().unwrap().contains("WorkItem 42"));
    assert!(
        failure["hint"]
            .as_str()
            .unwrap()
            .contains("get_workitem_comments")
    );
    assert!(!result.to_string().contains("private failure"));
    assert_eq!(harness.backend_calls().await, 2);
    let output = work_item_cli(&harness.mock)
        .args([
            "create-work-item",
            "--project",
            "Delivery",
            "--type",
            "Task",
            "--title",
            "Test",
            "--comment",
            "first",
            "--comment",
            "second",
        ])
        .output()
        .await
        .unwrap();
    let message = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        message.contains("WorkItem 42") && message.contains("comment 1"),
        "{message}"
    );
    assert_eq!(harness.backend_calls().await, 4);
    harness.shutdown().await;
}

#[tokio::test]
async fn upstream_values_never_reach_cli_or_mcp_errors() {
    for response in [
        ResponseTemplate::new(200)
            .set_body_json(json!({"id":42,"rev":"private synthetic upstream","fields":{}})),
        ResponseTemplate::new(400).set_body_json(json!({"message":"private synthetic upstream"})),
    ] {
        let mut harness =
            Harness::start_with(vec![Mock::given(method("GET")).respond_with(response)]).await;
        let reply=harness.request("tools/call",json!({"_meta":Harness::modern_meta(),"name":"get_work_item","arguments":{"id":42}})).await;
        let failure = assert_ok(&reply, "get_work_item");
        assert_eq!(failure["isError"], true);
        assert!(!failure.to_string().contains("private synthetic upstream"));
        let output = work_item_cli(&harness.mock)
            .args(["get-work-item", "42"])
            .output()
            .await
            .unwrap();
        assert!(!output.status.success());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("private synthetic upstream"));
        harness.shutdown().await;
    }
}

#[tokio::test]
async fn field_rejection_is_invalid_input_without_private_details() {
    let mut harness = Harness::start_with(vec![
        Mock::given(method("PATCH"))
            .respond_with(
                ResponseTemplate::new(400).set_body_json(json!({"message":"private field value"})),
            )
            .expect(2),
    ])
    .await;
    for (name, arguments) in [
        ("update_work_item", json!({"id":42,"tags":"new"})),
        (
            "manage_work_item_link",
            json!({"action":"add","source_id":42,"target":43}),
        ),
    ] {
        let reply = harness
            .request(
                "tools/call",
                json!({
                    "_meta":Harness::modern_meta(),"name":name,"arguments":arguments
                }),
            )
            .await;
        let result = assert_ok(&reply, name);
        assert_eq!(result["structuredContent"]["reason"], "invalid_input");
        assert!(!result.to_string().contains("private field value"));
    }
    harness.shutdown().await;
}

#[tokio::test]
async fn comments_after_creation_use_explicit_project() {
    for default in ["", "Other"] {
        let mut harness = Harness::start_with_env(
            vec![
                Mock::given(method("POST"))
                    .and(path_regex("/Delivery/_apis/wit/workitems/[^/]+$"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(
                        json!({"id":42,"url":"https://example.test/42","fields":{}}),
                    ))
                    .expect(1),
                Mock::given(method("POST"))
                    .and(path_regex("(?i)/Delivery/_apis/wit/workitems/42/comments$"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(
                        json!({"id":1,"text":"note","url":"https://example.test/1"}),
                    ))
                    .expect(1),
            ],
            &[("ADO_DEFAULT_PROJECT", default)],
        )
        .await;
        let reply=harness.request("tools/call", json!({"_meta":Harness::modern_meta(),"name":"create_work_item","arguments":{
            "project":"Delivery","type":"Task","fields":{"System.Title":"Example"},"comments":[{"author":"alice","text":"note"}]
        }})).await;
        let result = assert_ok(&reply, "create_work_item");
        assert_ne!(result["isError"], true, "{result}");
        harness.shutdown().await;
    }
}
