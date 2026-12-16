//! T05 abandon and reactivate use cases against a loopback REST backend.

use std::sync::atomic::{AtomicUsize, Ordering};

use azure_devops_client::pull_request::PrProfileCapabilities;
use rusty_azure_devops::domain::pull_request::{
    AbandonPullRequestParams, MergeStrategy, PrReason, PrWriteOutcome, ReactivatePullRequestParams,
    SetPullRequestAutoCompleteParams, SetPullRequestDraftParams,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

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

struct SequenceResponds {
    responses: Vec<ResponseTemplate>,
    cursor: AtomicUsize,
}

impl SequenceResponds {
    fn new(responses: Vec<ResponseTemplate>) -> Self {
        Self {
            responses,
            cursor: AtomicUsize::new(0),
        }
    }
}

impl Respond for SequenceResponds {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        let index = self.cursor.fetch_add(1, Ordering::SeqCst);
        self.responses
            .get(index)
            .or_else(|| self.responses.last())
            .cloned()
            .unwrap_or_else(|| ResponseTemplate::new(500))
    }
}

#[tokio::test]
async fn auto_complete_identity() {
    let server = MockServer::start().await;
    let caller = "30000000-0000-4000-8000-000000000001";
    let expected_head = "a".repeat(40);
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_refs(
        &server,
        "7.1",
        REPO_A,
        "heads/feature/login",
        refs_page(vec![branch("refs/heads/feature/login", 'a')]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/_apis/connectionData"))
        .and(query_param("api-version", "7.1-preview.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authenticatedUser": {
                "id": caller,
                "providerDisplayName": "Ada Lovelace"
            }
        })))
        .mount(&server)
        .await;

    let mut draft_pr = pull_request(42, "active");
    draft_pr["isDraft"] = json!(true);
    draft_pr["lastMergeSourceCommit"] = json!({"commitId": expected_head});

    let mut published_pr = draft_pr.clone();
    published_pr["isDraft"] = json!(false);

    let mut enabled_pr = published_pr.clone();
    enabled_pr["autoCompleteSetBy"] = json!({"id": caller, "displayName": "Ada Lovelace"});
    enabled_pr["completionOptions"] = json!({
        "mergeStrategy": "squash",
        "deleteSourceBranch": false,
        "transitionWorkItems": false,
        "bypassPolicy": false
    });

    let mut disabled_pr = published_pr.clone();
    disabled_pr["autoCompleteSetBy"] = Value::Null;

    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(SequenceResponds::new(vec![
            ResponseTemplate::new(200).set_body_json(draft_pr.clone()),
            ResponseTemplate::new(200).set_body_json(published_pr.clone()),
            ResponseTemplate::new(200).set_body_json(enabled_pr.clone()),
            ResponseTemplate::new(200).set_body_json(enabled_pr.clone()),
            ResponseTemplate::new(200).set_body_json(disabled_pr.clone()),
        ]))
        .mount(&server)
        .await;

    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(SequenceResponds::new(vec![
            ResponseTemplate::new(200).set_body_json(published_pr),
            ResponseTemplate::new(200).set_body_json(enabled_pr),
            ResponseTemplate::new(200).set_body_json(disabled_pr),
        ]))
        .mount(&server)
        .await;

    let ops = operations(&server, "7.1");

    let published = ops
        .set_pull_request_draft(SetPullRequestDraftParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            draft: false,
        })
        .await
        .expect("publish draft");
    assert_eq!(published.write_outcome, PrWriteOutcome::Applied);
    assert_eq!(published.data.is_draft, Some(false));

    let enabled = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: true,
            strategy: Some(MergeStrategy::Squash),
            expected_source_commit: Some(expected_head),
            confirm: Some(true),
        })
        .await
        .expect("enable auto-complete");
    assert_eq!(enabled.write_outcome, PrWriteOutcome::Applied);
    assert!(enabled.data.enabled);
    assert!(enabled.data.future_push_note.is_some());
    let enabled_by = enabled
        .data
        .auto_complete_set_by
        .as_ref()
        .map(|id| id.id.clone())
        .unwrap_or_default();

    let disabled = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: false,
            strategy: None,
            expected_source_commit: None,
            confirm: Some(true),
        })
        .await
        .expect("disable auto-complete");
    assert_eq!(disabled.write_outcome, PrWriteOutcome::Applied);
    assert!(!disabled.data.enabled);
    assert!(disabled.data.future_push_note.is_none());
    let disabled_by = disabled.data.auto_complete_set_by;

    let patches: Vec<Value> = server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|request| request.method == wiremock::http::Method::PATCH)
        .map(|request| serde_json::from_slice(&request.body).expect("json patch body"))
        .collect();
    assert_eq!(patches.len(), 3);
    let publish = &patches[0];

    assert_eq!(*publish, json!({"isDraft":false}));
    assert_eq!(enabled_by, caller);
    assert!(disabled_by.is_none());
}

#[tokio::test]
async fn draft_conversion_refused_when_auto_complete_enabled_and_inactive() {
    let server = MockServer::start().await;
    let caller = "30000000-0000-4000-8000-000000000001";
    mount_project(&server, "6.0", "Delivery").await;
    mount_repositories(&server, "6.0", repositories_page(vec![repo(REPO_A, "web")])).await;

    let mut armed = pull_request(42, "active");
    armed["isDraft"] = json!(false);
    armed["autoCompleteSetBy"] = json!({"id": caller, "displayName": "Ada"});

    let completed = pull_request(43, "completed");

    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(armed))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/43"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(completed))
        .mount(&server)
        .await;

    let ops = operations(&server, "6.0");

    let err = ops
        .set_pull_request_draft(SetPullRequestDraftParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            draft: true,
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::InvalidTransition);
    assert_eq!(err.write_outcome, Some(PrWriteOutcome::NotApplied));

    let err = ops
        .set_pull_request_draft(SetPullRequestDraftParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 43,
            draft: false,
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::InvalidTransition);
    assert_eq!(err.write_outcome, Some(PrWriteOutcome::NotApplied));
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 0);
}

#[tokio::test]
async fn auto_complete_validation_confirmation_and_preflight_guards() {
    let server = MockServer::start().await;
    let caller = "30000000-0000-4000-8000-000000000001";
    let head = "a".repeat(40);
    let stale = "b".repeat(40);
    mount_project(&server, "7.0", "Delivery").await;
    mount_repositories(&server, "7.0", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_refs(
        &server,
        "7.0",
        REPO_A,
        "heads/feature/login",
        refs_page(vec![branch("refs/heads/feature/login", 'a')]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/_apis/connectionData"))
        .and(query_param("api-version", "7.0-preview.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authenticatedUser": { "id": caller }
        })))
        .mount(&server)
        .await;

    let mut draft_pr = pull_request(42, "active");
    draft_pr["isDraft"] = json!(true);
    draft_pr["lastMergeSourceCommit"] = json!({"commitId": head});

    let mut published_pr = draft_pr.clone();
    published_pr["isDraft"] = json!(false);

    let mut inactive_pr = published_pr.clone();
    inactive_pr["status"] = json!("abandoned");

    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.0"))
        .respond_with(SequenceResponds::new(vec![
            ResponseTemplate::new(200).set_body_json(draft_pr),
            ResponseTemplate::new(200).set_body_json(published_pr),
            ResponseTemplate::new(200).set_body_json(inactive_pr),
        ]))
        .mount(&server)
        .await;

    let ops = operations(&server, "7.0");

    // Confirmation required in both enable and disable modes.
    let err = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: true,
            strategy: Some(MergeStrategy::Rebase),
            expected_source_commit: Some(head.clone()),
            confirm: Some(false),
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::ConfirmationRequired);

    let err = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: false,
            strategy: None,
            expected_source_commit: None,
            confirm: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::ConfirmationRequired);

    // Enable requires strategy and expected_source_commit.
    let err = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: true,
            strategy: None,
            expected_source_commit: Some(head.clone()),
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::InvalidInput);

    // Disable rejects strategy and expected_source_commit.
    let err = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: false,
            strategy: Some(MergeStrategy::Squash),
            expected_source_commit: None,
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::InvalidInput);

    let err = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: false,
            strategy: None,
            expected_source_commit: Some(head.clone()),
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::InvalidInput);
    assert_eq!(count(&server, wiremock::http::Method::GET).await, 0);

    // Draft PR cannot enable auto-complete.
    let err = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: true,
            strategy: Some(MergeStrategy::NoFastForward),
            expected_source_commit: Some(head.clone()),
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::InvalidTransition);

    // Stale expected_source_commit refuses before PATCH.
    let err = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: true,
            strategy: Some(MergeStrategy::RebaseMerge),
            expected_source_commit: Some(stale),
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::StaleSource);

    // Inactive PR refuses auto-complete.
    let err = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: false,
            strategy: None,
            expected_source_commit: None,
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::InvalidTransition);
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 0);
}

#[tokio::test]
async fn unsupported_clear_encoding_and_readback_failures() {
    let server = MockServer::start().await;
    let caller = "30000000-0000-4000-8000-000000000001";
    mount_project(&server, "6.0", "Delivery").await;
    mount_repositories(&server, "6.0", repositories_page(vec![repo(REPO_A, "web")])).await;

    let unsupported_ops = operations_with(&server, "6.0", |config| {
        config.capabilities_override = Some(PrProfileCapabilities {
            draft_toggle: false,
            auto_complete_enable: true,
            auto_complete_clear: None,
        });
    });

    let draft_err = unsupported_ops
        .set_pull_request_draft(SetPullRequestDraftParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            draft: false,
        })
        .await
        .unwrap_err();
    assert_eq!(draft_err.reason, PrReason::UnsupportedOperation);
    assert_eq!(draft_err.write_outcome, Some(PrWriteOutcome::NotApplied));

    let clear_err = unsupported_ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: false,
            strategy: None,
            expected_source_commit: None,
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(clear_err.reason, PrReason::UnsupportedOperation);
    assert_eq!(clear_err.write_outcome, Some(PrWriteOutcome::NotApplied));
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 0);

    // Applied PATCH followed by failed readback reports Applied + WriteResultUnavailable.
    let mut armed = pull_request(42, "active");
    armed["isDraft"] = json!(false);
    armed["autoCompleteSetBy"] = json!({"id": caller, "displayName": "Ada"});
    let mut cleared = armed.clone();
    cleared["autoCompleteSetBy"] = json!({"id": "00000000-0000-0000-0000-000000000000"});

    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(SequenceResponds::new(vec![
            ResponseTemplate::new(200).set_body_json(armed.clone()),
            ResponseTemplate::new(502),
            ResponseTemplate::new(502),
            ResponseTemplate::new(200).set_body_json(armed.clone()),
            ResponseTemplate::new(200).set_body_json(cleared.clone()),
        ]))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .and(wiremock::matchers::body_json(json!({
            "autoCompleteSetBy": { "id": "00000000-0000-0000-0000-000000000000" }
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(cleared))
        .mount(&server)
        .await;

    let ops = operations(&server, "6.0");
    let readback_err = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: false,
            strategy: None,
            expected_source_commit: None,
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(readback_err.reason, PrReason::WriteResultUnavailable);
    assert_eq!(readback_err.write_outcome, Some(PrWriteOutcome::Applied));

    // Nil GUID returned by 6.0 readback decodes as disabled (auto_complete_set_by: None).
    let cleared_state = ops
        .set_pull_request_auto_complete(SetPullRequestAutoCompleteParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            enabled: false,
            strategy: None,
            expected_source_commit: None,
            confirm: Some(true),
        })
        .await
        .expect("nil guid cleared");
    assert_eq!(cleared_state.write_outcome, PrWriteOutcome::Applied);
    assert!(!cleared_state.data.enabled);
    assert!(cleared_state.data.auto_complete_set_by.is_none());
}
