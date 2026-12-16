//! T03 create use case against a loopback REST backend.

use rusty_azure_devops::domain::pull_request::{
    CreatePullRequestParams, PrReason, PrWriteOutcome, UpdatePullRequestParams,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::*;

const SOURCE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TARGET_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn created(id: i64) -> Value {
    json!({
        "pullRequestId": id,
        "title": "Add login",
        "description": "Adds the login page",
        "status": "active",
        "isDraft": false,
        "sourceRefName": "refs/heads/feature/login",
        "targetRefName": "refs/heads/main",
        "creationDate": "2026-12-16T10:00:00Z",
        "createdBy": {"id": "20000000-0000-4000-8000-000000000001", "displayName": "Ada"},
        "repository": {
            "id": REPO_A,
            "name": "web",
            "webUrl": "https://example.invalid/Delivery/_git/web",
            "project": {"id": PROJECT, "name": "Delivery"}
        },
        "lastMergeSourceCommit": {"commitId": SOURCE_SHA},
        "lastMergeTargetCommit": {"commitId": TARGET_SHA},
        "mergeStatus": "succeeded",
        "reviewers": []
    })
}

fn page(items: Vec<Value>) -> Value {
    json!({"count": items.len(), "value": items})
}

async fn mount_branches(server: &MockServer, version: &str) {
    mount_refs(
        server,
        version,
        REPO_A,
        "heads/feature/login",
        refs_page(vec![
            json!({"name": "refs/heads/feature/login", "objectId": SOURCE_SHA}),
        ]),
    )
    .await;
    mount_refs(
        server,
        version,
        REPO_A,
        "heads/main",
        refs_page(vec![
            json!({"name": "refs/heads/main", "objectId": TARGET_SHA}),
        ]),
    )
    .await;
}

async fn mount_empty_search(server: &MockServer, version: &str) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests"
        )))
        .and(query_param("api-version", version))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![])))
        .mount(server)
        .await;
}

async fn mount_post(server: &MockServer, version: &str, response: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests"
        )))
        .and(query_param("api-version", version))
        .respond_with(response)
        .mount(server)
        .await;
}

fn params() -> CreatePullRequestParams {
    CreatePullRequestParams {
        project: "Delivery".to_string(),
        repository: "web".to_string(),
        source: "feature/login".to_string(),
        target: "main".to_string(),
        title: "Add login".to_string(),
        description: Some("Adds the login page".to_string()),
        draft: None,
    }
}

async fn post_count(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.method == wiremock::http::Method::POST)
        .count()
}

async fn patch_count(server: &MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.method == wiremock::http::Method::PATCH)
        .count()
}

fn update_params() -> UpdatePullRequestParams {
    UpdatePullRequestParams {
        project: "Delivery".to_string(),
        repository: "web".to_string(),
        pull_request_id: 42,
        title: None,
        description: None,
        target: None,
    }
}

async fn mount_current(server: &MockServer, version: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", version))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn mount_patch(server: &MockServer, version: &str, body: Value) {
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", version))
        .and(wiremock::matchers::body_json(body))
        .respond_with(ResponseTemplate::new(200).set_body_json(created(42)))
        .mount(server)
        .await;
}

#[tokio::test]
async fn lost_create() {
    let server = MockServer::start().await;
    mount_project(&server, "6.0", "Delivery").await;
    mount_repositories(&server, "6.0", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_branches(&server, "6.0").await;
    mount_empty_search(&server, "6.0").await;
    // The server accepted the request but the outcome never reached the
    // client; a 5xx on a write is an unknown outcome, not a refusal.
    mount_post(&server, "6.0", ResponseTemplate::new(503)).await;

    let error = operations(&server, "6.0")
        .create_pull_request(params())
        .await
        .expect_err("a lost response is not a confirmed refusal");
    assert_eq!(error.reason, PrReason::WriteOutcomeUnknown);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("unknown")
    );
    assert!(error.hint.contains("list_pull_requests"), "{}", error.hint);
    assert_eq!(post_count(&server).await, 1, "a write is dispatched once");
}

#[tokio::test]
async fn accepted_without_body_is_applied_and_not_repeated() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_branches(&server, "7.1").await;
    mount_empty_search(&server, "7.1").await;
    // Definitive success, but the created record cannot be read.
    mount_post(
        &server,
        "7.1",
        ResponseTemplate::new(201).set_body_string("not-json"),
    )
    .await;

    let error = operations(&server, "7.1")
        .create_pull_request(params())
        .await
        .expect_err("the stored state is unknown");
    assert_eq!(error.reason, PrReason::WriteResultUnavailable);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("applied")
    );
    assert_eq!(post_count(&server).await, 1);
}

#[tokio::test]
async fn duplicate_pair_is_refused_before_the_post() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_branches(&server, "7.1").await;
    let existing = created(41);
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests"
        )))
        .and(query_param("searchCriteria.status", "active"))
        .and(query_param(
            "searchCriteria.sourceRefName",
            "refs/heads/feature/login",
        ))
        .and(query_param(
            "searchCriteria.targetRefName",
            "refs/heads/main",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![existing])))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .create_pull_request(params())
        .await
        .expect_err("the pair already has an active pull request");
    assert_eq!(error.reason, PrReason::DuplicatePullRequest);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("not_applied")
    );
    assert_eq!(post_count(&server).await, 0, "nothing is created");
}

#[tokio::test]
async fn conflict_on_post_is_a_duplicate_not_a_retry() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_branches(&server, "7.1").await;
    mount_empty_search(&server, "7.1").await;
    mount_post(&server, "7.1", ResponseTemplate::new(409)).await;

    let error = operations(&server, "7.1")
        .create_pull_request(params())
        .await
        .expect_err("conflict");
    assert_eq!(error.reason, PrReason::DuplicatePullRequest);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("not_applied")
    );
    assert_eq!(post_count(&server).await, 1);
}

#[tokio::test]
async fn invalid_creates_never_reach_the_backend() {
    let server = MockServer::start().await;
    let operations = operations(&server, "7.1");
    let cases = [
        (
            CreatePullRequestParams {
                target: "feature/login".to_string(),
                ..params()
            },
            PrReason::InvalidInput,
        ),
        (
            CreatePullRequestParams {
                title: "   ".to_string(),
                ..params()
            },
            PrReason::InvalidInput,
        ),
        (
            CreatePullRequestParams {
                description: Some("é".repeat(4001)),
                ..params()
            },
            PrReason::InvalidInput,
        ),
        (
            CreatePullRequestParams {
                description: Some("a\u{0}b".to_string()),
                ..params()
            },
            PrReason::InvalidInput,
        ),
    ];
    for (case, reason) in cases {
        let error = operations.create_pull_request(case).await.unwrap_err();
        assert_eq!(error.reason, reason);
        assert_eq!(
            error.write_outcome.map(PrWriteOutcome::as_str),
            Some("not_applied")
        );
    }
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty()
    );
}

#[tokio::test]
async fn missing_branch_is_refused_before_the_post() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    // Only the target branch exists.
    mount_refs(
        &server,
        "7.1",
        REPO_A,
        "heads/main",
        refs_page(vec![
            json!({"name": "refs/heads/main", "objectId": TARGET_SHA}),
        ]),
    )
    .await;
    mount_refs(
        &server,
        "7.1",
        REPO_A,
        "heads/feature/login",
        refs_page(vec![]),
    )
    .await;

    let error = operations(&server, "7.1")
        .create_pull_request(params())
        .await
        .expect_err("the source branch does not exist");
    assert_eq!(error.reason, PrReason::NotFound);
    assert_eq!(post_count(&server).await, 0);
}

#[tokio::test]
async fn create_posts_the_body_and_returns_the_detail() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_branches(&server, "7.1").await;
    mount_empty_search(&server, "7.1").await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests"
        )))
        .and(query_param("api-version", "7.1"))
        .and(wiremock::matchers::body_json(json!({
            "sourceRefName": "refs/heads/feature/login",
            "targetRefName": "refs/heads/main",
            "title": "Add login",
            "isDraft": false,
            "description": "Adds the login page"
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(created(99)))
        .mount(&server)
        .await;

    let written = operations(&server, "7.1")
        .create_pull_request(params())
        .await
        .expect("created");
    assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
    assert_eq!(written.data.pull_request_id, 99);
    assert_eq!(
        written.data.source_ref_name.as_deref(),
        Some("refs/heads/feature/login")
    );
    assert_eq!(
        written.data.description.as_deref(),
        Some("Adds the login page")
    );
    assert_eq!(post_count(&server).await, 1);
}

#[tokio::test]
async fn sparse_patch() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", created(42)).await;
    mount_patch(&server, "7.1", json!({"description": ""})).await;

    let written = operations(&server, "7.1")
        .update_pull_request(UpdatePullRequestParams {
            description: Some(String::new()),
            ..update_params()
        })
        .await
        .expect("cleared description");
    assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
    let requests = server.received_requests().await.unwrap_or_default();
    let patch = requests
        .iter()
        .find(|request| request.method == wiremock::http::Method::PATCH)
        .expect("one patch");
    let body: Value = serde_json::from_slice(&patch.body).expect("json body");
    assert_eq!(body, json!({"description": ""}), "only supplied fields");
    assert!(body.get("title").is_none());
    assert!(body.get("targetRefName").is_none());
    assert!(body.get("status").is_none());

    // An update with no fields never reaches the backend.
    let empty = operations(&server, "7.1")
        .update_pull_request(update_params())
        .await
        .unwrap_err();
    assert_eq!(empty.reason, PrReason::InvalidInput);
    assert_eq!(
        empty.write_outcome.map(PrWriteOutcome::as_str),
        Some("not_applied")
    );
    assert_eq!(patch_count(&server).await, 1, "no empty patch");
}

#[tokio::test]
async fn patch_only_supplied_fields() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", created(42)).await;
    mount_patch(&server, "7.1", json!({"title": "Renamed"})).await;

    let written = operations(&server, "7.1")
        .update_pull_request(UpdatePullRequestParams {
            title: Some("Renamed".to_string()),
            ..update_params()
        })
        .await
        .expect("renamed");
    assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
    let requests = server.received_requests().await.unwrap_or_default();
    let patch = requests
        .iter()
        .find(|request| request.method == wiremock::http::Method::PATCH)
        .expect("one patch");
    let body: Value = serde_json::from_slice(&patch.body).expect("json body");
    assert_eq!(body, json!({"title": "Renamed"}));
}

#[tokio::test]
async fn retarget_is_verified_before_patching() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", created(42)).await;
    mount_refs(
        &server,
        "7.1",
        REPO_A,
        "heads/release/2",
        refs_page(vec![
            json!({"name": "refs/heads/release/2", "objectId": TARGET_SHA}),
        ]),
    )
    .await;
    let operations = operations(&server, "7.1");

    for (target, reason) in [
        ("main", PrReason::InvalidInput),
        ("feature/login", PrReason::InvalidInput),
    ] {
        let error = operations
            .update_pull_request(UpdatePullRequestParams {
                target: Some(target.to_string()),
                ..update_params()
            })
            .await
            .unwrap_err();
        assert_eq!(error.reason, reason, "{target}");
        assert_eq!(
            error.write_outcome.map(PrWriteOutcome::as_str),
            Some("not_applied")
        );
    }

    let missing = operations
        .update_pull_request(UpdatePullRequestParams {
            target: Some("release/3".to_string()),
            ..update_params()
        })
        .await
        .unwrap_err();
    assert_eq!(missing.reason, PrReason::NotFound);
    assert_eq!(
        patch_count(&server).await,
        0,
        "no patch before a verified retarget"
    );

    mount_patch(
        &server,
        "7.1",
        json!({"targetRefName": "refs/heads/release/2"}),
    )
    .await;
    let written = operations
        .update_pull_request(UpdatePullRequestParams {
            target: Some("release/2".to_string()),
            ..update_params()
        })
        .await
        .expect("retargeted");
    assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
    assert_eq!(patch_count(&server).await, 1);
}

#[tokio::test]
async fn non_active_pull_request_cannot_be_edited() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    let mut completed = created(42);
    completed["status"] = json!("completed");
    mount_current(&server, "7.1", completed).await;

    let error = operations(&server, "7.1")
        .update_pull_request(UpdatePullRequestParams {
            title: Some("Renamed".to_string()),
            ..update_params()
        })
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::InvalidTransition);
    assert_eq!(patch_count(&server).await, 0);
}

#[tokio::test]
async fn lost_update_is_dispatched_once() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", created(42)).await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .update_pull_request(UpdatePullRequestParams {
            title: Some("Renamed".to_string()),
            ..update_params()
        })
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::WriteOutcomeUnknown);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("unknown")
    );
    assert_eq!(
        patch_count(&server).await,
        1,
        "an update is dispatched once"
    );
}

#[tokio::test]
async fn confirmed_create_with_unverifiable_result_keeps_applied_outcome() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_branches(&server, "7.1").await;
    mount_empty_search(&server, "7.1").await;
    let mut foreign = created(99);
    foreign["repository"]["id"] = json!(REPO_B);
    mount_post(
        &server,
        "7.1",
        ResponseTemplate::new(201).set_body_json(foreign),
    )
    .await;

    let error = operations(&server, "7.1")
        .create_pull_request(params())
        .await
        .expect_err("the created record is outside the addressed scope");
    assert_eq!(error.reason, PrReason::ScopeUnverified);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("applied"),
        "a confirmed POST keeps its applied outcome even when the record is unusable"
    );
    assert_eq!(post_count(&server).await, 1);
}

#[tokio::test]
async fn confirmed_update_with_unverifiable_result_keeps_applied_outcome() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", created(42)).await;
    let mut foreign = created(42);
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
        .update_pull_request(UpdatePullRequestParams {
            title: Some("Renamed".to_string()),
            ..update_params()
        })
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::ScopeUnverified);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("applied")
    );
    assert_eq!(patch_count(&server).await, 1);
}

#[tokio::test]
async fn retarget_to_the_current_branch_is_omitted_when_other_edits_apply() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", created(42)).await;
    mount_patch(&server, "7.1", json!({"title": "Renamed"})).await;

    let written = operations(&server, "7.1")
        .update_pull_request(UpdatePullRequestParams {
            title: Some("Renamed".to_string()),
            target: Some("main".to_string()),
            ..update_params()
        })
        .await
        .expect("renamed without a redundant retarget");
    assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
    let requests = server.received_requests().await.unwrap_or_default();
    assert!(
        requests
            .iter()
            .all(|request| !request.url.path().ends_with("/refs")),
        "a no-op retarget must not read branch refs"
    );
}

#[tokio::test]
async fn update_accepts_a_sparse_patch_response() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_current(&server, "7.1", created(42)).await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 42,
            "title": "Renamed",
            "repository": {
                "id": REPO_A,
                "name": "web",
                "project": {"id": PROJECT, "name": "Delivery"}
            }
        })))
        .mount(&server)
        .await;

    let written = operations(&server, "7.1")
        .update_pull_request(UpdatePullRequestParams {
            title: Some("Renamed".to_string()),
            ..update_params()
        })
        .await
        .expect("a sparse patch response is still a confirmed update");
    assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
    assert!(
        written.data.status.is_none(),
        "an absent status stays absent"
    );
}

#[tokio::test]
async fn update_rejects_invalid_text_without_a_request() {
    let server = MockServer::start().await;
    let operations = operations(&server, "7.1");
    for case in [
        UpdatePullRequestParams {
            title: Some("   ".to_string()),
            ..update_params()
        },
        UpdatePullRequestParams {
            title: Some("a\nb".to_string()),
            ..update_params()
        },
        UpdatePullRequestParams {
            description: Some("é".repeat(4001)),
            ..update_params()
        },
        UpdatePullRequestParams {
            pull_request_id: 0,
            title: Some("Renamed".to_string()),
            ..update_params()
        },
    ] {
        let error = operations.update_pull_request(case).await.unwrap_err();
        assert_eq!(error.reason, PrReason::InvalidInput);
        assert_eq!(
            error.write_outcome.map(PrWriteOutcome::as_str),
            Some("not_applied")
        );
    }
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty()
    );
}
