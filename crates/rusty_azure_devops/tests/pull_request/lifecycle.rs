//! T05 abandon and reactivate use cases against a loopback REST backend.

use rusty_azure_devops::domain::pull_request::{
    AbandonPullRequestParams, PrReason, PrWriteOutcome, ReactivatePullRequestParams,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::*;

fn pull_request(id: i64, status: &str) -> Value {
    json!({
        "pullRequestId": id,
        "title": "Add login",
        "status": status,
        "isDraft": false,
        "sourceRefName": "refs/heads/feature/login",
        "targetRefName": "refs/heads/main",
        "createdBy": {"id": "20000000-0000-4000-8000-000000000001", "displayName": "Ada"},
        "repository": {
            "id": REPO_A,
            "name": "web",
            "webUrl": "https://example.invalid/Delivery/_git/web",
            "project": {"id": PROJECT, "name": "Delivery"}
        },
        "reviewers": []
    })
}

async fn mount_current(server: &MockServer, version: &str, status: &str) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", version))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request(42, status)))
        .mount(server)
        .await;
}

async fn mount_status_patch(server: &MockServer, version: &str, to: &str) {
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", version))
        .and(wiremock::matchers::body_json(json!({"status": to})))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request(42, to)))
        .mount(server)
        .await;
}

async fn count(server: &MockServer, method: wiremock::http::Method) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.method == method)
        .count()
}

fn abandon(confirm: bool) -> AbandonPullRequestParams {
    AbandonPullRequestParams {
        project: "Delivery".to_string(),
        repository: "web".to_string(),
        pull_request_id: 42,
        confirm: Some(confirm),
    }
}

#[tokio::test]
async fn preserve_history() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", "active").await;
    mount_status_patch(&server, "7.1", "abandoned").await;

    let operations = operations(&server, "7.1");

    // Without confirmation nothing is read or written.
    let unconfirmed = operations
        .abandon_pull_request(abandon(false))
        .await
        .unwrap_err();
    assert_eq!(unconfirmed.reason, PrReason::ConfirmationRequired);
    assert_eq!(
        unconfirmed.write_outcome.map(PrWriteOutcome::as_str),
        Some("not_applied")
    );
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 0);
    assert_eq!(count(&server, wiremock::http::Method::GET).await, 0);

    let before = 42;
    let written = operations
        .abandon_pull_request(abandon(true))
        .await
        .expect("abandoned");
    assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
    assert_eq!(written.data.pull_request_id, before, "the ID is preserved");
    assert_eq!(written.data.status.as_deref(), Some("abandoned"));
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 1);
    assert_eq!(
        count(&server, wiremock::http::Method::DELETE).await,
        0,
        "an abandoned pull request is never deleted"
    );
}

#[tokio::test]
async fn reactivate_preserves_id() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", "abandoned").await;
    mount_status_patch(&server, "7.1", "active").await;

    let written = operations(&server, "7.1")
        .reactivate_pull_request(ReactivatePullRequestParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
        })
        .await
        .expect("reactivated");
    assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
    assert_eq!(written.data.pull_request_id, 42);
    assert_eq!(written.data.status.as_deref(), Some("active"));
    let requests = server.received_requests().await.unwrap_or_default();
    let patch = requests
        .iter()
        .find(|request| request.method == wiremock::http::Method::PATCH)
        .expect("one patch");
    let body: Value = serde_json::from_slice(&patch.body).expect("json body");
    assert_eq!(
        body,
        json!({"status": "active"}),
        "status is the only field"
    );
}

#[tokio::test]
async fn completed_is_terminal() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", "completed").await;

    for reason in [
        operations(&server, "7.1")
            .abandon_pull_request(abandon(true))
            .await
            .unwrap_err()
            .reason,
        operations(&server, "7.1")
            .reactivate_pull_request(ReactivatePullRequestParams {
                project: "Delivery".to_string(),
                repository: "web".to_string(),
                pull_request_id: 42,
            })
            .await
            .unwrap_err()
            .reason,
    ] {
        assert_eq!(reason, PrReason::InvalidTransition);
    }
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 0);
}

#[tokio::test]
async fn repeated_transition_is_refused() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", "abandoned").await;

    let error = operations(&server, "7.1")
        .abandon_pull_request(abandon(true))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::InvalidTransition);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("not_applied")
    );
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 0);
}

#[tokio::test]
async fn confirmed_abandon_with_unverifiable_result_keeps_applied_outcome() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", "active").await;
    let mut foreign = pull_request(42, "abandoned");
    foreign["repository"]["id"] = json!(REPO_B);
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(foreign))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .abandon_pull_request(abandon(true))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::ScopeUnverified);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("applied")
    );
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 1);
}

#[tokio::test]
async fn abandon_with_sparse_result_is_unconfirmed() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", "active").await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 42,
            "repository": {
                "id": REPO_A,
                "name": "web",
                "project": {"id": PROJECT, "name": "Delivery"}
            }
        })))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .abandon_pull_request(abandon(true))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::WriteResultUnavailable);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("applied")
    );
}

#[tokio::test]
async fn lost_abandon_is_dispatched_once() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", "active").await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .abandon_pull_request(abandon(true))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::WriteOutcomeUnknown);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("unknown")
    );
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 1);
}
