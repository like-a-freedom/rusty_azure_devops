//! Keep this test in its own binary. Other dashboard tests can register the
//! same tracing callsite while a subscriber is being installed.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use azure_devops_client::dashboard::{AzureDashboardClient, DashboardClientConfig};
use rusty_azure_devops::{DashboardOperations, ListTeamsParams};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("captured log").write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn dashboard_operation_telemetry_logs_outcomes_and_cancellation() {
    const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
    let server = MockServer::start().await;
    for (route, body) in [
        (
            "Delivery".to_owned(),
            json!({"id": PROJECT, "name": "Delivery"}),
        ),
        (format!("{PROJECT}/teams"), json!({"count": 0, "value": []})),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/_apis/projects/{route}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    let mut config = DashboardClientConfig::new(server.uri(), "synthetic-pat");
    config.api_version = Some("7.1".into());
    let client = AzureDashboardClient::new(config).expect("loopback client");
    let operations = DashboardOperations::new(Arc::new(client));
    let list_teams = || {
        operations.list_teams(ListTeamsParams {
            project: "Delivery".into(),
            ..Default::default()
        })
    };

    let log = Capture::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    // Poll once, then drop the pending operation without a timer or a sleep.
    tokio::select! {
        biased;
        result = list_teams() => panic!("expected a pending read, got {result:?}"),
        () = std::future::ready(()) => {}
    }
    list_teams().await.expect("successful team lookup");

    let output = String::from_utf8(log.0.lock().expect("captured log").clone()).expect("UTF-8");
    let events: Vec<_> = output
        .lines()
        .filter(|line| line.contains("dashboard operation completed"))
        .collect();
    assert_eq!(events.len(), 2, "{output}");
    for event in &events {
        for field in [
            r#"operation="list_teams""#,
            r#"api_profile="7.1-preview.3""#,
            "duration_ms=",
        ] {
            assert!(event.contains(field), "missing {field} in {event}");
        }
    }
    assert!(
        events[0].contains(r#"classification="cancelled""#),
        "{output}"
    );
    assert!(
        events[1].contains(r#"classification="success""#),
        "{output}"
    );
    assert!(events[1].contains("request_count=2"), "{output}");
}
