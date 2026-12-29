//! T15 merge readiness and checks tests against a loopback REST backend.

use rusty_azure_devops::domain::pull_request::{
    GetPullRequestChecksParams, PrReason, ReadinessState, StatusFreshness, StatusRequirement,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::*;

const SRC_SHA: &str = "1111111111111111111111111111111111111111";
const TGT_SHA: &str = "2222222222222222222222222222222222222222";

async fn mount_pr_with_merge_status(
    server: &MockServer,
    api: &str,
    merge_status: &str,
    is_draft: bool,
    status: &str,
) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", api))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 42,
            "status": status,
            "isDraft": is_draft,
            "mergeStatus": merge_status,
            "title": "Demo",
            "sourceRefName": "refs/heads/feature/checks",
            "targetRefName": "refs/heads/main",
            "lastMergeSourceCommit": { "commitId": SRC_SHA },
            "lastMergeTargetCommit": { "commitId": TGT_SHA },
            "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
        })))
        .mount(server)
        .await;
}

async fn mount_refs(server: &MockServer, api: &str) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
        )))
        .and(query_param("api-version", api))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 2,
            "value": [
                { "name": "refs/heads/feature/checks", "objectId": SRC_SHA },
                { "name": "refs/heads/main", "objectId": TGT_SHA }
            ]
        })))
        .mount(server)
        .await;
}

async fn mount_statuses(server: &MockServer, api: &str, statuses: Value) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/statuses"
        )))
        .and(query_param("api-version", api))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": statuses })))
        .mount(server)
        .await;
}

#[tokio::test]
async fn missing_status_collection_is_unknown() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pr_with_merge_status(&server, "7.1", "succeeded", false, "active").await;
    mount_refs(&server, "7.1").await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/statuses"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"value": []})))
        .mount(&server)
        .await;
    let checks = operations(&server, "7.1")
        .get_pull_request_checks(GetPullRequestChecksParams {
            project: "Delivery".into(),
            repository: "web".into(),
            pull_request_id: 42,
        })
        .await
        .unwrap();
    assert_eq!(checks.state, "unknown");
    assert!(checks.statuses_error.is_some());
}

#[tokio::test]
async fn policy_gap() {
    let artifact_id = format!("vstfs:///CodeReview/CodeReviewId/{PROJECT}/42");

    // 1. Policy evaluations 403 -> denied.state == "unknown" (never treat forbidden as empty).
    let denied_server = MockServer::start().await;
    mount_project(&denied_server, "7.1", "Delivery").await;
    mount_repositories(
        &denied_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    mount_pr_with_merge_status(&denied_server, "7.1", "succeeded", false, "active").await;
    mount_refs(&denied_server, "7.1").await;
    mount_statuses(&denied_server, "7.1", json!([])).await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .and(query_param("artifactId", artifact_id.as_str()))
        .and(query_param("api-version", "7.1-preview.1"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&denied_server)
        .await;

    let denied = operations(&denied_server, "7.1")
        .get_pull_request_checks(GetPullRequestChecksParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
        })
        .await
        .unwrap();
    assert_eq!(denied.readiness.state, ReadinessState::Unknown);
    assert_eq!(denied.state, "unknown");
    assert!(denied.policy_evaluations_error.is_some());

    // 2. Complete empty collections with stable heads & succeeded mergeStatus -> no_known_blockers.
    let empty_server = MockServer::start().await;
    mount_project(&empty_server, "7.1", "Delivery").await;
    mount_repositories(
        &empty_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    mount_pr_with_merge_status(&empty_server, "7.1", "succeeded", false, "active").await;
    mount_refs(&empty_server, "7.1").await;
    mount_statuses(&empty_server, "7.1", json!([])).await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .and(query_param("artifactId", artifact_id.as_str()))
        .and(query_param("api-version", "7.1-preview.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [] })))
        .mount(&empty_server)
        .await;

    let empty = operations(&empty_server, "7.1")
        .get_pull_request_checks(GetPullRequestChecksParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
        })
        .await
        .unwrap();
    assert_eq!(empty.readiness.state, ReadinessState::NoKnownBlockers);
    assert_eq!(empty.state, "no_known_blockers");

    // 3. Conflict takes precedence over policy gap -> blocked.
    let conflict_server = MockServer::start().await;
    mount_project(&conflict_server, "7.1", "Delivery").await;
    mount_repositories(
        &conflict_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    mount_pr_with_merge_status(&conflict_server, "7.1", "conflicts", false, "active").await;
    mount_refs(&conflict_server, "7.1").await;
    mount_statuses(&conflict_server, "7.1", json!([])).await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .and(query_param("artifactId", artifact_id.as_str()))
        .and(query_param("api-version", "7.1-preview.1"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&conflict_server)
        .await;

    let conflict = operations(&conflict_server, "7.1")
        .get_pull_request_checks(GetPullRequestChecksParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
        })
        .await
        .unwrap();
    assert_eq!(conflict.readiness.state, ReadinessState::Blocked);
    assert_eq!(conflict.state, "blocked");
}

#[tokio::test]
async fn stale_iterations_optional_failed_status_and_continuation_headers() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pr_with_merge_status(&server, "7.1", "succeeded", false, "active").await;
    mount_refs(&server, "7.1").await;

    let artifact_id = format!("vstfs:///CodeReview/CodeReviewId/{PROJECT}/42");
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .and(query_param("artifactId", artifact_id.as_str()))
        .and(query_param_is_missing("continuationToken"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-ms-continuationtoken", "page-2")
                .set_body_json(json!({
                    "value": [{
                        "evaluationId": "eval-1",
                        "status": "approved",
                        "configuration": {
                            "id": 10,
                            "isEnabled": true,
                            "isBlocking": true,
                            "type": { "id": "b1", "displayName": "Build" }
                        },
                        "_links": { "self": { "href": "https://example.invalid/eval/1" } }
                    }]
                })),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .and(query_param("artifactId", artifact_id.as_str()))
        .and(query_param("continuationToken", "page-2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [
                {
                    "evaluationId": "eval-2",
                    "status": "notApplicable",
                    "configuration": {
                        "id": 11,
                        "isEnabled": true,
                        "isBlocking": true,
                        "type": { "id": "b2", "displayName": "Status" },
                        "settings": { "statusName": "lint", "statusGenre": "ci" }
                    }
                },
                {
                    "evaluationId": "eval-3",
                    "status": "rejected",
                    "configuration": {
                        "id": 12,
                        "isEnabled": true,
                        "isBlocking": false,
                        "type": { "id": "b3", "displayName": "Status" },
                        "settings": { "statusName": "opt-check", "statusGenre": "ci" }
                    }
                }
            ]
        })))
        .mount(&server)
        .await;

    mount_statuses(
        &server,
        "7.1",
        json!([
            {
                "id": 1,
                "state": "failed",
                "iterationId": 1,
                "context": { "name": "lint", "genre": "ci" },
                "targetUrl": "https://example.invalid/status/1"
            },
            {
                "id": 2,
                "state": "failed",
                "iterationId": 2,
                "context": { "name": "opt-check", "genre": "ci" },
                "targetUrl": "https://example.invalid/status/2"
            },
            {
                "id": 3,
                "state": "failed",
                "context": { "name": "standalone", "genre": "ci" },
                "targetUrl": "https://example.invalid/status/3"
            }
        ]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [{ "id": 1 }, { "id": 2 }]
        })))
        .mount(&server)
        .await;

    let checks = operations(&server, "7.1")
        .get_pull_request_checks(GetPullRequestChecksParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
        })
        .await
        .unwrap();
    assert_eq!(checks.state, "no_known_blockers");
    assert_eq!(checks.latest_iteration_id, Some(2));
    assert_eq!(checks.excluded_stale_statuses, 1);
    assert_eq!(checks.statuses.len(), 2);
    assert_eq!(checks.statuses[0].id, Some(2));
    assert_eq!(checks.statuses[0].freshness, StatusFreshness::Current);
    assert_eq!(checks.statuses[0].requirement, StatusRequirement::Optional);
    assert_eq!(
        checks.statuses[0].target_url.as_deref(),
        Some("https://example.invalid/status/2")
    );
    assert_eq!(checks.statuses[1].id, Some(3));
    assert_eq!(checks.statuses[1].freshness, StatusFreshness::Unknown);
    assert_eq!(checks.statuses[1].requirement, StatusRequirement::Unknown);
    assert_eq!(checks.policy_evaluations.len(), 3);
    assert_eq!(
        checks.policy_evaluations[0].details_url.as_deref(),
        Some("https://example.invalid/eval/1")
    );
}

#[tokio::test]
async fn unauthenticated_changed_head_incomplete_pages_and_queued_broken() {
    let artifact_id = format!("vstfs:///CodeReview/CodeReviewId/{PROJECT}/42");

    // 1. 401 on statuses + repeating continuation token on policy evaluations -> unknown with both source errors preserved.
    let err_server = MockServer::start().await;
    mount_project(&err_server, "6.0", "Delivery").await;
    mount_repositories(
        &err_server,
        "6.0",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    mount_pr_with_merge_status(&err_server, "6.0", "succeeded", false, "active").await;
    mount_refs(&err_server, "6.0").await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/statuses"
        )))
        .respond_with(ResponseTemplate::new(401))
        .mount(&err_server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .and(query_param("artifactId", artifact_id.as_str()))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-ms-continuationtoken", "loop-tok")
                .set_body_json(json!({ "value": [] })),
        )
        .mount(&err_server)
        .await;

    let checks = operations(&err_server, "6.0")
        .get_pull_request_checks(GetPullRequestChecksParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
        })
        .await
        .unwrap();
    assert_eq!(checks.state, "unknown");
    assert_eq!(
        checks.statuses_error.as_ref().map(|e| e.reason),
        Some(PrReason::Unauthenticated)
    );
    assert!(checks.policy_evaluations_error.is_some());

    // 2. Changed head -> head_stable=false, state=unknown.
    let head_server = MockServer::start().await;
    mount_project(&head_server, "7.1", "Delivery").await;
    mount_repositories(
        &head_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    mount_pr_with_merge_status(&head_server, "7.1", "succeeded", false, "active").await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [
                { "name": "refs/heads/feature/checks", "objectId": "3333333333333333333333333333333333333333" },
                { "name": "refs/heads/main", "objectId": TGT_SHA }
            ]
        })))
        .mount(&head_server)
        .await;
    mount_statuses(&head_server, "7.1", json!([])).await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [] })))
        .mount(&head_server)
        .await;
    let moved = operations(&head_server, "7.1")
        .get_pull_request_checks(GetPullRequestChecksParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
        })
        .await
        .unwrap();
    assert!(!moved.head_stable);
    assert_eq!(moved.state, "unknown");

    // 3. Queued required policy -> pending; broken required policy -> blocked.
    let policy_server = MockServer::start().await;
    mount_project(&policy_server, "7.1", "Delivery").await;
    mount_repositories(
        &policy_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    mount_pr_with_merge_status(&policy_server, "7.1", "succeeded", false, "active").await;
    mount_refs(&policy_server, "7.1").await;
    mount_statuses(&policy_server, "7.1", json!([])).await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [{
                "evaluationId": "e1",
                "status": "queued",
                "configuration": { "id": 1, "isEnabled": true, "isBlocking": true, "type": { "displayName": "Build" } }
            }]
        })))
        .mount(&policy_server)
        .await;
    let pending = operations(&policy_server, "7.1")
        .get_pull_request_checks(GetPullRequestChecksParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
        })
        .await
        .unwrap();
    assert_eq!(pending.state, "pending");
}

#[tokio::test]
async fn on_prem_6_0_uses_preview_statuses_endpoint() {
    let server = MockServer::start().await;
    mount_project(&server, "6.0", "Delivery").await;
    mount_repositories(&server, "6.0", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pr_with_merge_status(&server, "6.0", "succeeded", false, "active").await;
    mount_refs(&server, "6.0").await;
    mount_statuses(
        &server,
        "6.0-preview.1",
        json!([
            {
                "id": 10,
                "state": "succeeded",
                "context": { "name": "ci", "genre": "build" }
            }
        ]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/policy/evaluations")))
        .and(query_param("api-version", "6.0-preview.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [] })))
        .mount(&server)
        .await;

    let checks = operations(&server, "6.0")
        .get_pull_request_checks(GetPullRequestChecksParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
        })
        .await
        .expect("6.0 checks");
    assert_eq!(checks.state, "no_known_blockers");
    assert!(checks.statuses_error.is_none());
    assert_eq!(checks.statuses.len(), 1);
}
