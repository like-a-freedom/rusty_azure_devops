//! Wire-level tests for the dashboard REST adapter.
//!
//! Every fixture used here comes from `tests/fixtures/dashboard/`; its source
//! or synthetic status is documented in that directory's README. These tests
//! pin wire behavior and do not claim live compatibility for each API profile.
//!
//! What each test pins: the request method, the URI, the api-version, the
//! number of dispatches and the request body shape.

use std::path::PathBuf;
use std::time::Duration;

use azure_devops_client::dashboard::{
    AddWidgetRequest, ApiVersion, AzureDashboardClient, CreateDashboardRequest, DashboardClient,
    DashboardClientConfig, DashboardClientErrorKind, DashboardRecord, DashboardScope,
    DashboardScopeKind, Explicit, GridPosition, Mutation, RefreshInterval, RequestDeadline,
    UpdateWidgetRequest, WidgetSize, WriteOutcome,
};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
const TEAM: &str = "10000000-0000-4000-8000-000000000004";
const DASHBOARD: &str = "10000000-0000-4000-8000-000000000002";
const WIDGET: &str = "10000000-0000-4000-8000-000000000003";
const QUERY: &str = "10000000-0000-4000-8000-000000000005";

fn fixture(relative: &str) -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/dashboard")
        .join(relative);
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read fixture {}: {error}", path.display()));
    serde_json::from_str(&raw)
        .unwrap_or_else(|error| panic!("parse fixture {}: {error}", path.display()))
}

/// The loopback client is classified as an on-prem Server. Shift the published
/// zero-based REST sample into the valid one-based shape expected from that
/// profile while keeping the source fixture faithful to its documentation.
fn on_prem_response(mut response: serde_json::Value) -> serde_json::Value {
    fn shift_positions(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(object) => {
                if let Some(position) = object.get_mut("position")
                    && let Some(position) = position.as_object_mut()
                {
                    for coordinate in ["row", "column"] {
                        if let Some(value) = position.get(coordinate).and_then(|v| v.as_i64()) {
                            position.insert(coordinate.into(), json!(value + 1));
                        }
                    }
                }
                for child in object.values_mut() {
                    shift_positions(child);
                }
            }
            serde_json::Value::Array(values) => {
                for child in values {
                    shift_positions(child);
                }
            }
            _ => {}
        }
    }
    shift_positions(&mut response);
    response
}

fn client(endpoint: &str, version: ApiVersion) -> AzureDashboardClient {
    let mut config = DashboardClientConfig::new(endpoint, "fixture-pat");
    config.api_version = Some(version.major_minor().to_string());
    AzureDashboardClient::new(config).expect("dashboard client")
}

async fn dispatch_count(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .map(|requests| requests.len())
        .unwrap_or_default()
}

async fn server_with_delayed_body(delay: Duration) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind listener");
    let address = listener.local_addr().expect("listener address");
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept request");
        let mut request = [0; 4096];
        let _ = socket.read(&mut request).await;
        socket
            .write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 2\r\nConnection: close\r\n\r\n")
            .await
            .expect("write success headers");
        socket.flush().await.expect("flush success headers");
        tokio::time::sleep(delay).await;
        let _ = socket.write_all(b"{}").await;
    });
    (format!("http://{address}"), task)
}

/// One request per endpoint family must carry that family's api-version.
/// `-preview.3` for dashboards, `-preview.2` for widgets, `-preview.1` for
/// the catalog, and stable `major.minor` for Core and WIT.
#[tokio::test]
async fn api_versions_are_scoped_to_endpoint_family() {
    for version in ApiVersion::SUPPORTED {
        let server = MockServer::start().await;
        let endpoint = server.uri();

        for (expected, call) in [
            (
                version.major_minor(),
                (
                    "/_apis/projects/Delivery",
                    fixture("responses/project.json"),
                ),
            ),
            (
                version.dashboards(),
                (
                    &format!("/{PROJECT}/_apis/dashboard/dashboards")[..],
                    fixture("responses/list_dashboards.json"),
                ),
            ),
            (
                version.widgets(),
                (
                    &format!("/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets")[..],
                    on_prem_response(fixture("responses/get_widgets.json")),
                ),
            ),
            (
                version.widget_types(),
                (
                    &format!("/{PROJECT}/_apis/dashboard/widgettypes")[..],
                    fixture("responses/widget_types.json"),
                ),
            ),
        ] {
            Mock::given(method("GET"))
                .and(path(call.0))
                .and(query_param("api-version", expected))
                .respond_with(ResponseTemplate::new(200).set_body_json(call.1))
                .expect(1)
                .mount(&server)
                .await;
        }

        let dashboard_client = client(&endpoint, version);
        let deadline = dashboard_client.deadline();

        dashboard_client
            .get_project("Delivery", deadline.clone())
            .await
            .expect("get_project");
        dashboard_client
            .list_dashboards(PROJECT, deadline.clone())
            .await
            .expect("list_dashboards");
        dashboard_client
            .get_widgets(
                &DashboardScope::project(PROJECT),
                DASHBOARD,
                deadline.clone(),
            )
            .await
            .expect("get_widgets");
        dashboard_client
            .get_widget_types(PROJECT, deadline)
            .await
            .expect("get_widget_types");
        server.verify().await;
    }
}

/// The scope decides the path: a team dashboard carries the team segment, a
/// project dashboard does not, and an on-prem endpoint keeps its collection
/// prefix while a cloud-style endpoint without one appends the organization.
#[tokio::test]
async fn scope_path_keeps_collection_and_team_segments() {
    let server = MockServer::start().await;
    let dashboard_path =
        format!("/tfs/DefaultCollection/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}");
    let team_dashboard_path =
        format!("/tfs/DefaultCollection/{PROJECT}/{TEAM}/_apis/dashboard/dashboards/{DASHBOARD}");

    Mock::given(method("GET"))
        .and(path(dashboard_path.clone()))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(on_prem_response(fixture(
                "responses/get_dashboard_with_widgets.json",
            ))),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(team_dashboard_path.clone()))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(on_prem_response(fixture(
                "responses/get_dashboard_with_widgets.json",
            ))),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/tfs/DefaultCollection/_apis/projects/{PROJECT}/teams"
        )))
        .and(query_param("$top", "26"))
        .and(query_param("$skip", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture("responses/teams.json")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/tfs/DefaultCollection/_apis/projects/{PROJECT}/teams/{TEAM}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(fixture("responses/teams.json")["value"][0].clone()),
        )
        .expect(1)
        .mount(&server)
        .await;

    let on_prem = client(
        &format!("{}/tfs/DefaultCollection", server.uri()),
        ApiVersion::V6_0,
    );
    let deadline = on_prem.deadline();

    on_prem
        .get_dashboard(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            deadline.clone(),
        )
        .await
        .expect("project dashboard path");
    on_prem
        .get_dashboard(
            &DashboardScope::team(PROJECT, TEAM),
            DASHBOARD,
            deadline.clone(),
        )
        .await
        .expect("team dashboard path");
    on_prem
        .list_teams(PROJECT, 26, 0, deadline.clone())
        .await
        .expect("list_teams");
    on_prem
        .get_team(PROJECT, TEAM, deadline)
        .await
        .expect("get_team");

    server.verify().await;

    // A base without a collection segment gets the organization appended, which
    // is how the cloud form of the same configuration is addressed.
    let cloud = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/demo/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}"
        )))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(on_prem_response(fixture(
                "responses/get_dashboard_with_widgets.json",
            ))),
        )
        .expect(1)
        .mount(&cloud)
        .await;
    let mut config = DashboardClientConfig::new(cloud.uri(), "fixture-pat");
    config.organization = Some("demo".into());
    config.api_version = Some("7.1".into());
    let cloud_client = AzureDashboardClient::new(config).expect("cloud client");
    cloud_client
        .get_dashboard(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            cloud_client.deadline(),
        )
        .await
        .expect("organization segment");
    cloud.verify().await;
}

#[tokio::test]
async fn cloud_base_with_organization_in_path_does_not_duplicate_it() {
    let cloud = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/demo/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}"
        )))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(on_prem_response(fixture(
                "responses/get_dashboard_with_widgets.json",
            ))),
        )
        .expect(1)
        .mount(&cloud)
        .await;

    let mut config = DashboardClientConfig::new(format!("{}/demo", cloud.uri()), "fixture-pat");
    config.organization = Some("demo".into());
    config.api_version = Some("7.1".into());
    let dashboard_client = AzureDashboardClient::new(config).expect("cloud client");

    dashboard_client
        .get_dashboard(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            dashboard_client.deadline(),
        )
        .await
        .expect("the organization path must occur once");

    cloud.verify().await;
}

/// The catalog is queried with `WidgetScope` (`project_Team`), not with a
/// `DashboardScope` value: the two enums share no vocabulary and the catalog
/// covers the whole project, so it must not carry a team segment either.
#[tokio::test]
async fn catalog_uses_widget_scope_not_dashboard_scope() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/widgettypes")))
        .and(query_param("$scope", "project_Team"))
        .and(query_param("api-version", "7.1-preview.1"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("responses/widget_types.json")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let catalog = dashboard_client
        .get_widget_types(PROJECT, dashboard_client.deadline())
        .await
        .expect("catalog");
    assert_eq!(catalog.len(), 3);
    server.verify().await;

    let requests = server.received_requests().await.expect("requests");
    let query = requests[0].url.query().expect("query string");
    assert!(
        query.contains("$scope=project_Team"),
        "catalog must send the documented scope, got {query}"
    );
    assert!(
        !query.contains("dashboardScope"),
        "catalog must not send a dashboard scope, got {query}"
    );
}

/// A deprecated `typeId` is descriptive metadata, not the global write key.
/// Catalog entries without `contributionId` remain read-only.
#[tokio::test]
async fn catalog_does_not_promote_legacy_type_id_to_contribution_id() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/widgettypes")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "widgetTypes": [{
                "typeId": "Microsoft.VSO.Dashboards.SprintBurndown",
                "name": "Sprint Burndown",
                "allowedSizes": [{"rowSpan": 1, "columnSpan": 2}]
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let catalog = dashboard_client
        .get_widget_types(PROJECT, dashboard_client.deadline())
        .await
        .expect("catalog");

    assert_eq!(catalog.len(), 1);
    assert_eq!(catalog[0].contribution_id, None);
    server.verify().await;
}

/// A list response without `value` is not an empty list. Reporting zero results
/// there would tell the caller "nothing exists" when the answer is unreadable.
#[tokio::test]
async fn malformed_list_is_not_empty_success() {
    let without_value = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "count": 0 })))
        .mount(&without_value)
        .await;
    let dashboard_client = client(&without_value.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .list_dashboards(PROJECT, dashboard_client.deadline())
        .await
        .expect_err("missing value must fail");
    assert_eq!(
        error.kind(),
        DashboardClientErrorKind::UnexpectedResponse,
        "{error}"
    );

    let wrong_value_type = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "count": 1, "value": {} })))
        .mount(&wrong_value_type)
        .await;
    let dashboard_client = client(&wrong_value_type.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .list_dashboards(PROJECT, dashboard_client.deadline())
        .await
        .expect_err("non-array value must fail");
    assert_eq!(error.kind(), DashboardClientErrorKind::UnexpectedResponse);

    let empty_but_readable = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(fixture("responses/list_dashboards_empty.json")),
        )
        .mount(&empty_but_readable)
        .await;
    let dashboard_client = client(&empty_but_readable.uri(), ApiVersion::V7_1);
    let list = dashboard_client
        .list_dashboards(PROJECT, dashboard_client.deadline())
        .await
        .expect("empty list is a success");
    assert!(list.is_empty());
}

#[tokio::test]
async fn incomplete_team_page_is_rejected() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/_apis/projects/{PROJECT}/teams")))
        .and(query_param("$top", "2"))
        .and(query_param("$skip", "4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 2,
            "value": []
        })))
        .expect(1)
        .mount(&server)
        .await;

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .list_teams(PROJECT, 2, 4, dashboard_client.deadline())
        .await
        .expect_err("an incomplete page must not be reported as empty");
    assert_eq!(error.kind(), DashboardClientErrorKind::UnexpectedResponse);
}

/// A count larger than the returned page means the directory cannot be
/// reported as a complete list.
#[tokio::test]
async fn incomplete_dashboard_collection_is_rejected() {
    let server = MockServer::start().await;
    let mut body = fixture("responses/list_dashboards.json");
    body["count"] = json!(3);
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(&server)
        .await;

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .list_dashboards(PROJECT, dashboard_client.deadline())
        .await
        .expect_err("an incomplete directory must not be reported as complete");

    assert_eq!(error.kind(), DashboardClientErrorKind::UnexpectedResponse);
}

/// A write outcome is decided by what the server said, never by hope: 2xx is
/// applied, a 4xx is a definitive rejection, a 5xx may have been applied.
#[tokio::test]
async fn mutations_classify_definitive_and_unknown_outcomes() {
    let created_body = on_prem_response(fixture("responses/get_dashboard_with_widgets.json"));

    let ok = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(ResponseTemplate::new(201).set_body_json(created_body.clone()))
        .expect(1)
        .mount(&ok)
        .await;
    let dashboard_client = client(&ok.uri(), ApiVersion::V7_1);
    let created = dashboard_client
        .create_dashboard(
            &DashboardScope::project(PROJECT),
            &CreateDashboardRequest::new("Release sync", 0),
            dashboard_client.deadline(),
        )
        .await
        .expect("create");
    match created {
        Mutation::Applied(dashboard) => {
            assert_eq!(dashboard.id, DASHBOARD);
            assert_eq!(dashboard.revision.as_deref(), Some("7"));
        }
        Mutation::AppliedWithoutResult => panic!("a described result must be reported"),
    }
    ok.verify().await;

    // 2xx without a usable body: applied, no representation. A caller that
    // needs the ID has to re-read instead of inventing one.
    let empty_success = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&empty_success)
        .await;
    let dashboard_client = client(&empty_success.uri(), ApiVersion::V7_1);
    let created = dashboard_client
        .create_dashboard(
            &DashboardScope::project(PROJECT),
            &CreateDashboardRequest::new("Release sync", 0),
            dashboard_client.deadline(),
        )
        .await
        .expect("applied without result");
    assert_eq!(created, Mutation::AppliedWithoutResult);

    let rejected = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(
            ResponseTemplate::new(400).set_body_json(fixture("errors/version_mismatch.json")),
        )
        .mount(&rejected)
        .await;
    let dashboard_client = client(&rejected.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .create_dashboard(
            &DashboardScope::project(PROJECT),
            &CreateDashboardRequest::new("Release sync", 0),
            dashboard_client.deadline(),
        )
        .await
        .expect_err("400 is a rejection");
    assert_eq!(error.kind(), DashboardClientErrorKind::UpstreamRejected);
    assert_eq!(error.status(), Some(400));
    assert_eq!(error.write_outcome(), Some(WriteOutcome::NotApplied));
    assert_eq!(error.reason(), "upstream_rejected");

    let conflict = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets/{WIDGET}"
        )))
        .respond_with(ResponseTemplate::new(409))
        .mount(&conflict)
        .await;
    let dashboard_client = client(&conflict.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .patch_widget(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            WIDGET,
            &UpdateWidgetRequest::from_observed(
                Some("3".to_string()),
                "Key requirements",
                "ms.example.Tile",
                GridPosition { row: 0, column: 0 },
                WidgetSize {
                    rows: 1,
                    columns: 1,
                },
            ),
            dashboard_client.deadline(),
        )
        .await
        .expect_err("409 is a conflict");
    assert_eq!(error.kind(), DashboardClientErrorKind::Conflict);
    assert_eq!(error.reason(), "revision_conflict");
    assert_eq!(error.write_outcome(), Some(WriteOutcome::NotApplied));

    let unavailable = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets/{WIDGET}"
        )))
        .respond_with(ResponseTemplate::new(500))
        .mount(&unavailable)
        .await;
    let dashboard_client = client(&unavailable.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .delete_widget(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            WIDGET,
            dashboard_client.deadline(),
        )
        .await
        .expect_err("500 leaves the outcome unknown");
    assert_eq!(error.kind(), DashboardClientErrorKind::WriteOutcomeUnknown);
    assert_eq!(error.write_outcome(), Some(WriteOutcome::Unknown));
    assert_eq!(error.reason(), "write_outcome_unknown");

    // A timeout after dispatch is an unknown outcome, not a rejection.
    let slow = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(
            ResponseTemplate::new(201)
                .set_body_json(created_body)
                .set_delay(Duration::from_millis(600)),
        )
        .mount(&slow)
        .await;
    let mut config = DashboardClientConfig::new(slow.uri(), "fixture-pat");
    config.api_version = Some("7.1".into());
    config.operation_budget = Duration::from_millis(250);
    let dashboard_client = AzureDashboardClient::new(config).expect("client");
    let error = dashboard_client
        .create_dashboard(
            &DashboardScope::project(PROJECT),
            &CreateDashboardRequest::new("Release sync", 0),
            dashboard_client.deadline(),
        )
        .await
        .expect_err("timeout");
    assert_eq!(error.kind(), DashboardClientErrorKind::WriteOutcomeUnknown);
    assert_eq!(error.write_outcome(), Some(WriteOutcome::Unknown));
    assert_eq!(error.reason(), "write_outcome_unknown");
    assert_eq!(dispatch_count(&slow).await, 1);
}

#[tokio::test]
async fn successful_write_with_slow_body_reports_applied_without_result() {
    let (endpoint, server) = server_with_delayed_body(Duration::from_millis(600)).await;
    let mut config = DashboardClientConfig::new(endpoint, "fixture-pat");
    config.api_version = Some("7.1".into());
    config.operation_budget = Duration::from_millis(250);
    let client = AzureDashboardClient::new(config).expect("client");

    let result = client
        .create_dashboard(
            &DashboardScope::project(PROJECT),
            &CreateDashboardRequest::new("Release sync", 0),
            client.deadline(),
        )
        .await;

    assert_eq!(
        result.expect("2xx confirms the write was applied"),
        Mutation::AppliedWithoutResult
    );
    server.await.expect("server task");
}

#[tokio::test]
async fn server_error_classification_does_not_read_an_oversized_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500).set_body_string("x".repeat(1024)))
        .mount(&server)
        .await;
    let mut config = DashboardClientConfig::new(server.uri(), "fixture-pat");
    config.api_version = Some("7.1".into());
    config.max_body_bytes = 32;
    let client = AzureDashboardClient::new(config).expect("client");

    let error = client
        .create_dashboard(
            &DashboardScope::project(PROJECT),
            &CreateDashboardRequest::new("Release sync", 0),
            client.deadline(),
        )
        .await
        .expect_err("a 5xx write outcome is unknown");

    assert_eq!(error.kind(), DashboardClientErrorKind::WriteOutcomeUnknown);
    assert_eq!(error.status(), Some(500));
    assert_eq!(error.write_outcome(), Some(WriteOutcome::Unknown));
}

/// A write is dispatched once. A retried POST is a duplicate dashboard.
#[tokio::test]
async fn mutation_is_never_replayed() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(ResponseTemplate::new(503).set_body_json(json!({"message": "unavailable"})))
        .expect(1)
        .mount(&server)
        .await;

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .create_dashboard(
            &DashboardScope::project(PROJECT),
            &CreateDashboardRequest::new("Release sync", 0),
            dashboard_client.deadline(),
        )
        .await
        .expect_err("503");
    assert_eq!(error.write_outcome(), Some(WriteOutcome::Unknown));
    assert_eq!(
        dispatch_count(&server).await,
        1,
        "a write must reach the server at most once"
    );
    server.verify().await;

    // The same request body is what the caller sent: no `widgets`, no invented
    // metadata: widget creation is a separate operation.
    let requests = server.received_requests().await.expect("requests");
    let body: serde_json::Value =
        serde_json::from_slice(&requests[0].body).expect("request body is JSON");
    assert!(body.get("widgets").is_none(), "{body}");
    assert_eq!(body["dashboardScope"], "project");
    assert_eq!(body["name"], "Release sync");
}

#[tokio::test]
async fn dashboard_create_request_maps_team_scope_and_refresh_to_rest_fields() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/{TEAM}/_apis/dashboard/dashboards"
        )))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let client = client(&server.uri(), ApiVersion::V7_1);
    let request =
        CreateDashboardRequest::new("Release sync", 15).with_description("Team operating view");
    assert_eq!(
        client
            .create_dashboard(
                &DashboardScope::team(PROJECT, TEAM),
                &request,
                client.deadline(),
            )
            .await
            .expect("create dashboard"),
        Mutation::AppliedWithoutResult
    );
    server.verify().await;

    let requests = server.received_requests().await.expect("requests");
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).expect("JSON body");
    assert_eq!(body["dashboardScope"], "project_Team");
    assert_eq!(body["refreshInterval"], 15);
    assert_eq!(body["name"], "Release sync");
    assert_eq!(body["description"], "Team operating view");
    assert!(body.get("widgets").is_none());
}

/// Microsoft documents both `200` with a body and `204` without one for these
/// DELETE endpoints. Both documented success statuses are accepted.
#[tokio::test]
async fn delete_accepts_empty_200_and_204() {
    let with_body = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}"
        )))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&with_body)
        .await;
    let dashboard_client = client(&with_body.uri(), ApiVersion::V7_1);
    dashboard_client
        .delete_dashboard(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            dashboard_client.deadline(),
        )
        .await
        .expect("200 without body");
    with_body.verify().await;

    let no_content = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets/{WIDGET}"
        )))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&no_content)
        .await;
    let dashboard_client = client(&no_content.uri(), ApiVersion::V7_1);
    dashboard_client
        .delete_widget(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            WIDGET,
            dashboard_client.deadline(),
        )
        .await
        .expect("204");
    no_content.verify().await;
}

/// A redirect is never followed — it would move the PAT to another host — and a
/// decoded body is capped.
#[tokio::test]
async fn rejects_redirect_and_limits_decoded_body() {
    let redirect = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", "https://attacker.invalid/collect")
                .set_body_string(""),
        )
        .expect(1)
        .mount(&redirect)
        .await;

    let dashboard_client = client(&redirect.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .list_dashboards(PROJECT, dashboard_client.deadline())
        .await
        .expect_err("a redirect is an error");
    assert_eq!(error.kind(), DashboardClientErrorKind::Redirect, "{error}");
    assert_eq!(
        dispatch_count(&redirect).await,
        1,
        "the redirect target must not be requested"
    );
    redirect.verify().await;

    let large = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(4 * 1024)))
        .mount(&large)
        .await;

    let mut config = DashboardClientConfig::new(large.uri(), "fixture-pat");
    config.api_version = Some("7.1".into());
    config.max_body_bytes = 1024;
    let dashboard_client = AzureDashboardClient::new(config).expect("client");
    let error = dashboard_client
        .list_dashboards(PROJECT, dashboard_client.deadline())
        .await
        .expect_err("oversized body");
    assert_eq!(
        error.kind(),
        DashboardClientErrorKind::ResponseTooLarge,
        "{error}"
    );
    assert_eq!(error.reason(), "response_too_large");
}

/// A read may be replayed once on a transient failure; the replay itself must
/// honour the operation deadline.
#[tokio::test]
async fn read_is_replayed_once_within_the_deadline() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("responses/list_dashboards.json")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let deadline = dashboard_client.deadline();
    let list = dashboard_client
        .list_dashboards(PROJECT, deadline.clone())
        .await
        .expect("replayed read");
    assert_eq!(list.len(), 2);
    assert_eq!(deadline.request_count(), 2);
    assert_eq!(dispatch_count(&server).await, 2);
}

/// A throttling answer is reported with its `Retry-After`, and a retry that
/// would outlive the operation is not attempted.
#[tokio::test]
async fn throttled_read_reports_retry_after_without_exceeding_the_deadline() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "3600"))
        .expect(1)
        .mount(&server)
        .await;

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .list_dashboards(PROJECT, dashboard_client.deadline())
        .await
        .expect_err("429");
    assert_eq!(error.kind(), DashboardClientErrorKind::Throttled);
    assert_eq!(error.retry_after(), Some(Duration::from_secs(3600)));
    assert_eq!(
        dispatch_count(&server).await,
        1,
        "a retry that cannot fit the deadline must not be dispatched"
    );
}

/// A standards-compliant HTTP-date Retry-After must prevent an early replay.
#[tokio::test]
async fn throttled_read_honors_http_date_retry_after() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "Fri, 02 Jan 2099 00:00:00 GMT"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .list_dashboards(PROJECT, dashboard_client.deadline())
        .await
        .expect_err("the long server delay must not be retried inside the short deadline");

    assert_eq!(error.kind(), DashboardClientErrorKind::Throttled);
    assert!(
        error
            .retry_after()
            .is_some_and(|delay| delay.as_secs() > 1_000_000_000)
    );
    assert_eq!(dispatch_count(&server).await, 1);
}

/// An elapsed HTTP-date means an immediate retry and is still reported as a
/// present, zero-second Retry-After value.
#[tokio::test]
async fn throttled_read_reports_elapsed_http_date_retry_after_as_zero() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/dashboard/dashboards")))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "Sun, 06 Nov 1994 08:49:37 GMT"),
        )
        .expect(2)
        .mount(&server)
        .await;

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let error = dashboard_client
        .list_dashboards(PROJECT, dashboard_client.deadline())
        .await
        .expect_err("429 after the allowed immediate replay");

    assert_eq!(error.kind(), DashboardClientErrorKind::Throttled);
    assert_eq!(error.retry_after(), Some(Duration::ZERO));
    assert_eq!(dispatch_count(&server).await, 2);
}

/// An expired deadline is a local failure: no request leaves the process, and a
/// write is reported as definitely not applied.
#[tokio::test]
async fn expired_deadline_makes_no_request() {
    let server = MockServer::start().await;
    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let expired = RequestDeadline::new(Duration::ZERO);

    let error = dashboard_client
        .list_dashboards(PROJECT, expired.clone())
        .await
        .expect_err("expired deadline");
    assert_eq!(error.kind(), DashboardClientErrorKind::DeadlineExceeded);

    let error = dashboard_client
        .create_dashboard(
            &DashboardScope::project(PROJECT),
            &CreateDashboardRequest::new("Release sync", 0),
            expired,
        )
        .await
        .expect_err("expired deadline");
    assert_eq!(error.write_outcome(), Some(WriteOutcome::NotApplied));

    assert_eq!(dispatch_count(&server).await, 0);
}

/// The widget settings payload keeps three distinct states end to end.
#[tokio::test]
async fn widget_settings_absence_and_null_survive_the_wire() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets/{WIDGET}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(on_prem_response(fixture("responses/get_widget.json"))),
        )
        .expect(1)
        .mount(&server)
        .await;

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let widget = dashboard_client
        .get_widget(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            WIDGET,
            dashboard_client.deadline(),
        )
        .await
        .expect("widget");
    match &widget.settings {
        Explicit::Value(serde_json::Value::String(raw)) => {
            let parsed: serde_json::Value = serde_json::from_str(raw).expect("settings are JSON");
            assert!(parsed.get("queryId").is_some());
        }
        other => panic!("expected an opaque settings string, got {other:?}"),
    }
    // The fixture is a shape sample, not a server capture. The test adapts it
    // to the loopback Server's 1-based coordinate basis before checking the
    // adapter's declared 0-based representation.
    assert_eq!(
        widget.position,
        Some(GridPosition { row: 1, column: 0 }),
        "the adapter translates reported cells into the declared 0-based basis"
    );
    assert_eq!(widget.revision.as_deref(), Some("4"));

    let null_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets/{WIDGET}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(fixture("responses/get_widget_settings_null.json")),
        )
        .expect(1)
        .mount(&null_server)
        .await;
    let null_client = client(&null_server.uri(), ApiVersion::V7_1);
    let widget = null_client
        .get_widget(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            WIDGET,
            null_client.deadline(),
        )
        .await
        .expect("widget with null settings");
    assert_eq!(widget.settings, Explicit::Null);
}

/// The widget patch body carries the addressing facts the adapter owns and the
/// caller's chosen fields, and nothing else.
#[tokio::test]
async fn widget_patch_body_keeps_addressing_facts_and_chosen_fields() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets/{WIDGET}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(on_prem_response(fixture("responses/get_widget.json"))),
        )
        .expect(1)
        .mount(&server)
        .await;

    // The loopback endpoint is a Server, so the declared 0-based cell 1/0 is
    // sent as the profile's 1-based 2/1, and the identity fields travel with it.
    let body = UpdateWidgetRequest {
        dashboard_revision: Some("7".into()),
        name: "Key requirements".into(),
        contribution_id:
            "ms.vss-dashboards-web.Microsoft.VisualStudioOnline.Dashboards.QueryScalarWidget".into(),
        position: GridPosition { row: 1, column: 0 },
        size: WidgetSize {
            rows: 1,
            columns: 2,
        },
        ..UpdateWidgetRequest::from_observed(
            Some("3".to_string()),
            "Key requirements",
            "ms.vss-dashboards-web.Microsoft.VisualStudioOnline.Dashboards.QueryScalarWidget",
            GridPosition { row: 1, column: 0 },
            WidgetSize {
                rows: 1,
                columns: 2,
            },
        )
    };

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    let applied = dashboard_client
        .patch_widget(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            WIDGET,
            &body,
            dashboard_client.deadline(),
        )
        .await
        .expect("patch");
    assert!(matches!(applied, Mutation::Applied(_)));
    server.verify().await;

    let requests = server.received_requests().await.expect("requests");
    let sent: serde_json::Value =
        serde_json::from_slice(&requests[0].body).expect("patch body is JSON");
    assert_eq!(sent["id"], WIDGET);
    assert_eq!(sent["eTag"], "3");
    assert_eq!(sent["dashboard"]["eTag"], "7");
    assert_eq!(
        sent["position"]["row"], 2,
        "the declared row 1 is sent on the server's 1-based basis"
    );
    assert_eq!(
        sent["position"]["column"], 1,
        "the declared column 0 is sent on the server's 1-based basis"
    );
    assert_eq!(sent["size"]["columnSpan"], 2);
    assert_eq!(sent["contributionId"], body.contribution_id);
    assert!(sent.get("settings").is_none(), "{sent}");
    assert!(sent.get("settingsVersion").is_none(), "{sent}");
}

/// A widget add sends the catalog key, the coordinates and the settings mode it
/// was given — and never a deprecated `typeId`.
#[tokio::test]
async fn widget_create_body_uses_the_catalog_contribution_id() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(on_prem_response(fixture("responses/get_widget.json"))),
        )
        .expect(1)
        .mount(&server)
        .await;

    let body = AddWidgetRequest {
        name: "Key requirements".into(),
        contribution_id:
            "ms.vss-dashboards-web.Microsoft.VisualStudioOnline.Dashboards.QueryScalarWidget".into(),
        position: GridPosition { row: 0, column: 0 },
        size: WidgetSize {
            rows: 1,
            columns: 1,
        },
        settings: Some(json!({"queryId": QUERY, "defaultBackgroundColor": "#5c197b"}).to_string()),
        settings_version: None,
    };

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    dashboard_client
        .create_widget(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            &body,
            dashboard_client.deadline(),
        )
        .await
        .expect("create widget");
    server.verify().await;

    let requests = server.received_requests().await.expect("requests");
    let sent: serde_json::Value =
        serde_json::from_slice(&requests[0].body).expect("create body is JSON");
    assert_eq!(sent["contributionId"], body.contribution_id);
    assert!(sent.get("typeId").is_none(), "{sent}");
    assert_eq!(
        sent["position"]["column"], 1,
        "the declared column 0 is sent on the server's 1-based basis"
    );
    assert_eq!(sent["position"]["row"], 1);
    assert!(
        sent["settings"]
            .as_str()
            .expect("settings string")
            .contains("queryId")
    );
}

/// An unreadable CA file fails at construction, where the operator can fix it,
/// instead of at the first request.
#[tokio::test]
async fn unreadable_ca_certificate_fails_at_construction() {
    let mut config = DashboardClientConfig::new("https://dev.azure.com", "fixture-pat");
    config.ca_cert = Some("/nonexistent/dashboard-ca.pem".into());
    let error = AzureDashboardClient::new(config).expect_err("missing CA file");
    assert_eq!(error.kind(), DashboardClientErrorKind::ConfigurationError);
}

/// A metadata edit is a PUT of the observed dashboard without `widgets`:
/// sending an empty collection there would replace the layout.
#[tokio::test]
async fn dashboard_replace_sends_metadata_without_widgets() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(fixture("responses/get_dashboard_with_widgets.json")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let observed = DashboardRecord {
        id: DASHBOARD.into(),
        name: "Release sync".into(),
        description: Some("Key requirements for the release sync".into()),
        revision: Some("7".into()),
        web_url: Some(format!(
            "https://dev.azure.com/demo/_apis/dashboard/dashboards/{DASHBOARD}"
        )),
        scope_kind: Some(DashboardScopeKind::Project),
        refresh: Some(RefreshInterval::EveryMinutes(5)),
        position: Some(1),
        owner_id: Some("10000000-0000-4000-8000-000000000009".into()),
        team_id: Some("00000000-0000-0000-0000-000000000000".into()),
        widgets: None,
    };
    let body =
        azure_devops_client::dashboard::UpdateDashboardMetadataRequest::from_observed(&observed)
            .with_name("Release sync")
            .with_description("Key requirements for the release sync")
            .with_refresh_interval_minutes(5);

    let dashboard_client = client(&server.uri(), ApiVersion::V7_1);
    dashboard_client
        .replace_dashboard_metadata(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            &body,
            dashboard_client.deadline(),
        )
        .await
        .expect("replace metadata");
    server.verify().await;

    let requests = server.received_requests().await.expect("requests");
    assert_eq!(requests[0].method.as_str(), "PUT");
    let sent: serde_json::Value =
        serde_json::from_slice(&requests[0].body).expect("put body is JSON");
    assert!(sent.get("widgets").is_none(), "{sent}");
    assert_eq!(sent["eTag"], "7");
    assert_eq!(sent["dashboardScope"], "project");
    assert_eq!(sent["refreshInterval"], 5);
    assert_eq!(sent["ownerId"], "10000000-0000-4000-8000-000000000009");
}

/// A Query Tile captured from a real server survives the adapter unchanged:
/// the settings payload is opaque, and the 1-based cell it reports becomes the
/// declared 0-based one.
#[tokio::test]
async fn query_tile_settings_pass_through_unchanged() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets/{WIDGET}"
        )))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture("responses/query_tile_widget.json")),
        )
        .expect(1)
        .mount(&server)
        .await;

    let dashboard_client = client(&server.uri(), ApiVersion::V6_0);
    let widget = dashboard_client
        .get_widget(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            WIDGET,
            dashboard_client.deadline(),
        )
        .await
        .expect("widget");
    let settings = widget
        .settings
        .value()
        .and_then(|value| value.as_str())
        .expect("opaque settings string");
    let parsed: serde_json::Value = serde_json::from_str(settings).expect("settings are JSON");
    assert_eq!(parsed["queryId"], QUERY);
    assert_eq!(parsed["defaultBackgroundColor"], "#5c197b");
    assert_eq!(
        widget.position,
        Some(GridPosition { row: 0, column: 0 }),
        "the server's 1/1 cell is published as the declared 0/0"
    );
    assert_eq!(widget.settings_version.map(|v| v.major), Some(1));
    server.verify().await;
}

#[tokio::test]
async fn invalid_server_coordinates_are_rejected_without_overflow() {
    for row in [0, i32::MIN] {
        let server = MockServer::start().await;
        let mut widget = on_prem_response(fixture("responses/get_widget.json"));
        widget["position"]["row"] = json!(row);
        Mock::given(method("GET"))
            .and(path(format!(
                "/{PROJECT}/_apis/dashboard/dashboards/{DASHBOARD}/widgets/{WIDGET}"
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(widget))
            .expect(1)
            .mount(&server)
            .await;

        let client = client(&server.uri(), ApiVersion::V6_0);
        let error = client
            .get_widget(
                &DashboardScope::project(PROJECT),
                DASHBOARD,
                WIDGET,
                client.deadline(),
            )
            .await
            .expect_err("zero and underflowing server coordinates are invalid");

        assert_eq!(error.kind(), DashboardClientErrorKind::UnexpectedResponse);
        server.verify().await;
    }
}

#[tokio::test]
async fn negative_declared_coordinates_are_rejected_before_a_server_write() {
    let server = MockServer::start().await;
    let client = client(&server.uri(), ApiVersion::V6_0);
    let error = client
        .create_widget(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            &AddWidgetRequest {
                name: "Widget".into(),
                contribution_id: "ms.example.Widget".into(),
                position: GridPosition { row: -1, column: 0 },
                size: WidgetSize {
                    rows: 1,
                    columns: 1,
                },
                settings: None,
                settings_version: None,
            },
            client.deadline(),
        )
        .await
        .expect_err("negative user coordinates are invalid even after basis translation");

    assert_eq!(error.kind(), DashboardClientErrorKind::InvalidArgument);
    assert_eq!(dispatch_count(&server).await, 0);
}

// A confirmed successful write must never become a retryable rejection when
// its representation exceeds the response limit.
#[tokio::test]
async fn oversized_successful_write_is_applied_without_result() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(201).set_body_string("x".repeat(1024)))
        .mount(&server)
        .await;
    let mut config = DashboardClientConfig::new(server.uri(), "fixture-pat");
    config.api_version = Some("7.1".into());
    config.max_body_bytes = 32;
    let client = AzureDashboardClient::new(config).expect("client");
    let result = client
        .create_dashboard(
            &DashboardScope::project(PROJECT),
            &CreateDashboardRequest::new("Board", 0),
            client.deadline(),
        )
        .await;
    assert_eq!(
        result.expect("confirmed applied"),
        Mutation::AppliedWithoutResult
    );
}

#[tokio::test]
async fn incomplete_widget_collection_is_rejected() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"count":2,"value":[]})))
        .mount(&server)
        .await;
    let client = client(&server.uri(), ApiVersion::V7_1);
    let error = client
        .get_widgets(
            &DashboardScope::project(PROJECT),
            DASHBOARD,
            client.deadline(),
        )
        .await
        .expect_err("incomplete collection cannot authorize deletion");
    assert_eq!(error.kind(), DashboardClientErrorKind::UnexpectedResponse);
}
