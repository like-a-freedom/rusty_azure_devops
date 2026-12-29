//! T12 reviewer assignment tests against a loopback REST backend.

use rusty_azure_devops::domain::pull_request::{
    AddPullRequestReviewerParams, CreatePullRequestThreadParams, ListPullRequestReviewersParams,
    PrReason, PrWriteOutcome, PullRequestVote, RemovePullRequestReviewerParams,
    VotePullRequestParams,
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use crate::support::*;

const REVIEWER_A: &str = "30000000-0000-4000-8000-000000000001";
const REVIEWER_REQ: &str = "30000000-0000-4000-8000-000000000002";
const REVIEWER_NEW: &str = "30000000-0000-4000-8000-000000000003";
const REVIEWER_UNKNOWN_REQ: &str = "30000000-0000-4000-8000-000000000004";
const GROUP_ID: &str = "40000000-0000-4000-8000-000000000001";

fn reviewers_route() -> String {
    format!("/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/reviewers")
}

#[tokio::test]
async fn reviewer_writes_refuse_pull_request_from_another_scope() {
    for (repository, project) in [(REPO_B, PROJECT), (REPO_A, REPO_B)] {
        let server = MockServer::start().await;
        mount_project(&server, "7.1", "Delivery").await;
        mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
        Mock::given(method("GET"))
            .and(path(format!(
                "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
            )))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "pullRequestId": 42, "status": "active", "title": "Demo",
                "repository": {"id": repository, "project": {"id": project}}
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/_apis/connectionData"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"authenticatedUser": {"id": CALLER_ID}})),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(reviewers_route()))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "value": [{"id": REVIEWER_A, "vote": 0, "isRequired": false}]
            })))
            .mount(&server)
            .await;
        let ops = operations(&server, "7.1");
        let error = ops
            .add_pull_request_reviewer(AddPullRequestReviewerParams {
                project: "Delivery".into(),
                repository: "web".into(),
                pull_request_id: 42,
                reviewer_id: REVIEWER_A.into(),
                required: None,
            })
            .await
            .unwrap_err();
        assert_eq!(error.write_outcome, Some(PrWriteOutcome::NotApplied));
        assert_eq!(error.reason, PrReason::ScopeUnverified);
        let error = ops
            .create_pull_request_thread(CreatePullRequestThreadParams {
                project: "Delivery".into(),
                repository: "web".into(),
                pull_request_id: 42,
                content: "Comment".into(),
                anchor: None,
            })
            .await
            .unwrap_err();
        assert_eq!(error.write_outcome, Some(PrWriteOutcome::NotApplied));
        assert_eq!(error.reason, PrReason::ScopeUnverified);
        let error = ops
            .remove_pull_request_reviewer(RemovePullRequestReviewerParams {
                project: "Delivery".into(),
                repository: "web".into(),
                pull_request_id: 42,
                reviewer_id: REVIEWER_A.into(),
                confirm: Some(true),
            })
            .await
            .unwrap_err();
        assert_eq!(error.write_outcome, Some(PrWriteOutcome::NotApplied));
        assert_eq!(error.reason, PrReason::ScopeUnverified);
        let error = ops
            .vote_pull_request(VotePullRequestParams {
                project: "Delivery".into(),
                repository: "web".into(),
                pull_request_id: 42,
                vote: PullRequestVote::Approve,
                expected_source_commit: HEAD_OLD.into(),
            })
            .await
            .unwrap_err();
        assert_eq!(error.write_outcome, Some(PrWriteOutcome::NotApplied));
        assert_eq!(error.reason, PrReason::ScopeUnverified);
        let requests = server.received_requests().await.unwrap();
        assert!(
            !requests
                .iter()
                .any(|r| r.url.path().ends_with("/reviewers") || r.method != "GET")
        );
    }
}

#[tokio::test]
async fn preserve_vote() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 42,
            "status": "active",
            "title": "Demo",
            "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(reviewers_route()))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 2,
            "value": [
                {
                    "id": REVIEWER_A,
                    "displayName": "Alice",
                    "uniqueName": "alice@example.com",
                    "vote": 10,
                    "isRequired": false
                },
                {
                    "id": REVIEWER_REQ,
                    "displayName": "Policy Owner",
                    "vote": 0,
                    "isRequired": true
                }
            ]
        })))
        .mount(&server)
        .await;

    let ops = operations(&server, "7.1");
    let existing = ops
        .add_pull_request_reviewer(AddPullRequestReviewerParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            reviewer_id: REVIEWER_A.to_string(),
            required: None,
        })
        .await
        .expect("re-adding optional reviewer keeps vote");
    assert_eq!(existing.write_outcome, PrWriteOutcome::NotApplied);
    let existing = existing.data;
    assert_eq!(existing.vote, 10);

    let blocked = ops
        .remove_pull_request_reviewer(RemovePullRequestReviewerParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            reviewer_id: REVIEWER_REQ.to_string(),
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(blocked.reason, PrReason::PolicyBlocked);

    let list = ops
        .list_pull_request_reviewers(ListPullRequestReviewersParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            limit: None,
            cursor: None,
        })
        .await
        .expect("list reviewers");
    assert_eq!(list.items.len(), 2);

    let requests = server.received_requests().await.unwrap_or_default();
    let repeat_puts = requests
        .iter()
        .filter(|request| request.method == "PUT")
        .count();
    let protected_deletes = requests
        .iter()
        .filter(|request| request.method == "DELETE")
        .count();
    assert_eq!(repeat_puts, 0);
    assert_eq!(protected_deletes, 0);
}

#[tokio::test]
async fn group_attribution_and_add_remove_flows() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 42,
            "status": "active",
            "title": "Demo",
            "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(reviewers_route()))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 3,
            "value": [
                {
                    "id": REVIEWER_A,
                    "displayName": "Alice",
                    "vote": 10,
                    "isRequired": false,
                    "votedFor": [{
                        "id": GROUP_ID,
                        "displayName": "Platform Team"
                    }]
                },
                {
                    "id": GROUP_ID,
                    "displayName": "Platform Team",
                    "vote": 10,
                    "isRequired": true,
                    "isContainer": true
                },
                {
                    "id": REVIEWER_UNKNOWN_REQ,
                    "displayName": "Mystery Reviewer",
                    "vote": 0
                }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("{}/{REVIEWER_NEW}", reviewers_route())))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": REVIEWER_NEW,
            "displayName": "Bob",
            "vote": 0,
            "isRequired": true
        })))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("{}/{REVIEWER_A}", reviewers_route())))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let ops = operations(&server, "7.1");
    let page1 = ops
        .list_pull_request_reviewers(ListPullRequestReviewersParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            limit: Some(2),
            cursor: None,
        })
        .await
        .expect("page 1");
    assert_eq!(page1.items.len(), 2);
    assert_eq!(page1.items[0].voted_for.len(), 1);
    assert_eq!(page1.items[0].voted_for[0].id, GROUP_ID);
    assert_eq!(page1.items[1].is_container, Some(true));
    let page2 = ops
        .list_pull_request_reviewers(ListPullRequestReviewersParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            limit: Some(2),
            cursor: page1.next_cursor,
        })
        .await
        .expect("page 2");
    assert_eq!(page2.items.len(), 1);
    assert_eq!(page2.items[0].identity.id, REVIEWER_UNKNOWN_REQ);

    // Adding new required reviewer sends PUT {"vote": 0, "isRequired": true}.
    let added = ops
        .add_pull_request_reviewer(AddPullRequestReviewerParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            reviewer_id: REVIEWER_NEW.to_string(),
            required: Some(true),
        })
        .await
        .expect("add required reviewer");
    assert_eq!(added.write_outcome, PrWriteOutcome::Applied);
    assert_eq!(added.data.vote, 0);
    assert_eq!(added.data.is_required, Some(true));

    // Incompatible assignment (optional reviewer asked as required) is refused.
    let incompatible = ops
        .add_pull_request_reviewer(AddPullRequestReviewerParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            reviewer_id: REVIEWER_A.to_string(),
            required: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(incompatible.reason, PrReason::InvalidTransition);
    assert_eq!(incompatible.write_outcome, Some(PrWriteOutcome::NotApplied));

    // Unavailable isRequired field refuses both add-when-present and remove.
    let unknown_add = ops
        .add_pull_request_reviewer(AddPullRequestReviewerParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            reviewer_id: REVIEWER_UNKNOWN_REQ.to_string(),
            required: None,
        })
        .await
        .unwrap_err();
    assert_eq!(unknown_add.reason, PrReason::UpstreamRejected);

    let unknown_remove = ops
        .remove_pull_request_reviewer(RemovePullRequestReviewerParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            reviewer_id: REVIEWER_UNKNOWN_REQ.to_string(),
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(unknown_remove.reason, PrReason::UpstreamRejected);

    // Unconfirmed removal refuses without DELETE.
    let unconfirmed = ops
        .remove_pull_request_reviewer(RemovePullRequestReviewerParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            reviewer_id: REVIEWER_A.to_string(),
            confirm: None,
        })
        .await
        .unwrap_err();
    assert_eq!(unconfirmed.reason, PrReason::ConfirmationRequired);

    // Confirmed optional removal sends DELETE.
    let removed = ops
        .remove_pull_request_reviewer(RemovePullRequestReviewerParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            reviewer_id: REVIEWER_A.to_string(),
            confirm: Some(true),
        })
        .await
        .expect("remove optional reviewer");
    assert_eq!(removed.write_outcome, PrWriteOutcome::Applied);
    assert!(removed.data.removed);

    let requests = server.received_requests().await.unwrap_or_default();
    let puts: Vec<_> = requests.iter().filter(|r| r.method == "PUT").collect();
    assert_eq!(puts.len(), 1);
    let put_body: serde_json::Value = serde_json::from_slice(&puts[0].body).unwrap();
    assert_eq!(put_body, json!({"vote": 0, "isRequired": true}));
    assert_eq!(requests.iter().filter(|r| r.method == "DELETE").count(), 1);
}

#[tokio::test]
async fn inactive_pr_and_missing_reviewer_refusals() {
    let server = MockServer::start().await;
    mount_project(&server, "6.0", "Delivery").await;
    mount_repositories(&server, "6.0", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 42,
            "status": "completed",
            "title": "Done",
            "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
        })))
        .mount(&server)
        .await;

    let ops = operations(&server, "6.0");
    let inactive = ops
        .add_pull_request_reviewer(AddPullRequestReviewerParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            reviewer_id: REVIEWER_NEW.to_string(),
            required: None,
        })
        .await
        .unwrap_err();
    assert_eq!(inactive.reason, PrReason::InvalidTransition);
    assert_eq!(inactive.write_outcome, Some(PrWriteOutcome::NotApplied));
}

const CALLER_ID: &str = "50000000-0000-4000-8000-000000000001";
const HEAD_OLD: &str = "1111111111111111111111111111111111111111";
const HEAD_NEW: &str = "2222222222222222222222222222222222222222";

struct SequenceResponds {
    calls: AtomicUsize,
    responses: Vec<ResponseTemplate>,
}

impl Respond for SequenceResponds {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        let idx = self.calls.fetch_add(1, Ordering::SeqCst);
        self.responses
            .get(idx)
            .or_else(|| self.responses.last())
            .cloned()
            .unwrap_or_else(|| ResponseTemplate::new(500))
    }
}

#[tokio::test]
async fn caller_vote() {
    // 1. All 5 votes in design order map to [10, 5, 0, -5, -10].
    let mut votes = Vec::new();
    for (variant, expected_num) in [
        (PullRequestVote::Approve, 10),
        (PullRequestVote::ApproveWithSuggestions, 5),
        (PullRequestVote::Reset, 0),
        (PullRequestVote::Wait, -5),
        (PullRequestVote::Reject, -10),
    ] {
        let server = MockServer::start().await;
        mount_project(&server, "7.1", "Delivery").await;
        mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
        Mock::given(method("GET"))
            .and(path("/_apis/connectionData"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "authenticatedUser": { "id": CALLER_ID }
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!(
                "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
            )))
            .and(query_param("api-version", "7.1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "pullRequestId": 42,
                "status": "active",
                "title": "Demo",
                "sourceRefName": "refs/heads/feature/vote",
                "targetRefName": "refs/heads/main",
                "lastMergeSourceCommit": { "commitId": HEAD_OLD },
                "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!(
                "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
            )))
            .and(query_param("api-version", "7.1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "count": 1,
                "value": [{ "name": "refs/heads/feature/vote", "objectId": HEAD_OLD }]
            })))
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path(format!("{}/{CALLER_ID}", reviewers_route())))
            .and(query_param("api-version", "7.1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": CALLER_ID,
                "displayName": "Caller",
                "vote": expected_num,
                "isRequired": false
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path(reviewers_route()))
            .and(query_param("api-version", "7.1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "count": 1,
                "value": [{
                    "id": CALLER_ID,
                    "displayName": "Caller",
                    "vote": expected_num,
                    "isRequired": false
                }]
            })))
            .mount(&server)
            .await;

        let ops = operations(&server, "7.1");
        let res = ops
            .vote_pull_request(VotePullRequestParams {
                project: "Delivery".to_string(),
                repository: "web".to_string(),
                pull_request_id: 42,
                vote: variant,
                expected_source_commit: HEAD_OLD.to_string(),
            })
            .await
            .unwrap();
        assert_eq!(res.write_outcome, PrWriteOutcome::Applied);
        assert!(!res.data.head_changed_after_vote);
        assert_eq!(res.data.observed_source_commit, HEAD_OLD);
        votes.push(res.data.reviewer.vote);

        let requests = server.received_requests().await.unwrap_or_default();
        let puts: Vec<_> = requests.iter().filter(|r| r.method == "PUT").collect();
        assert_eq!(puts.len(), 1);
        let put_body: serde_json::Value = serde_json::from_slice(&puts[0].body).unwrap();
        assert_eq!(put_body, json!({ "vote": expected_num }));
    }
    assert_eq!(votes, [10, 5, 0, -5, -10]);

    // 2. Stale preflight (branch moved while PR still shows old SHA) -> 0 PUTs.
    let stale_server = MockServer::start().await;
    mount_project(&stale_server, "7.1", "Delivery").await;
    mount_repositories(
        &stale_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/_apis/connectionData"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authenticatedUser": { "id": CALLER_ID }
        })))
        .mount(&stale_server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 42,
            "status": "active",
            "title": "Demo",
            "sourceRefName": "refs/heads/feature/vote",
            "lastMergeSourceCommit": { "commitId": HEAD_OLD },
            "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
        })))
        .mount(&stale_server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{ "name": "refs/heads/feature/vote", "objectId": HEAD_NEW }]
        })))
        .mount(&stale_server)
        .await;
    let stale_ops = operations(&stale_server, "7.1");
    let stale_err = stale_ops
        .vote_pull_request(VotePullRequestParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            vote: PullRequestVote::Approve,
            expected_source_commit: HEAD_OLD.to_string(),
        })
        .await
        .unwrap_err();
    assert_eq!(stale_err.reason, PrReason::StaleSource);
    assert_eq!(stale_err.write_outcome, Some(PrWriteOutcome::NotApplied));
    let stale_puts = stale_server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|r| r.method == "PUT")
        .count();
    assert_eq!(stale_puts, 0);

    // 3. Push races preflight -> PUT runs once, post-write re-read reports head drift without retry.
    let race_server = MockServer::start().await;
    mount_project(&race_server, "7.1", "Delivery").await;
    mount_repositories(
        &race_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/_apis/connectionData"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authenticatedUser": { "id": CALLER_ID }
        })))
        .mount(&race_server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .respond_with(SequenceResponds {
            calls: AtomicUsize::new(0),
            responses: vec![
                ResponseTemplate::new(200).set_body_json(json!({
                    "pullRequestId": 42,
                    "status": "active",
                    "title": "Demo",
                    "sourceRefName": "refs/heads/feature/vote",
                    "lastMergeSourceCommit": { "commitId": HEAD_OLD },
                    "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
                })),
                ResponseTemplate::new(200).set_body_json(json!({
                    "pullRequestId": 42,
                    "status": "active",
                    "title": "Demo",
                    "sourceRefName": "refs/heads/feature/vote",
                    "lastMergeSourceCommit": { "commitId": HEAD_NEW },
                    "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
                })),
            ],
        })
        .mount(&race_server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
        )))
        .respond_with(SequenceResponds {
            calls: AtomicUsize::new(0),
            responses: vec![
                ResponseTemplate::new(200).set_body_json(json!({
                    "count": 1,
                    "value": [{ "name": "refs/heads/feature/vote", "objectId": HEAD_OLD }]
                })),
                ResponseTemplate::new(200).set_body_json(json!({
                    "count": 1,
                    "value": [{ "name": "refs/heads/feature/vote", "objectId": HEAD_NEW }]
                })),
            ],
        })
        .mount(&race_server)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("{}/{CALLER_ID}", reviewers_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": CALLER_ID,
            "displayName": "Caller",
            "vote": 10,
            "isRequired": false
        })))
        .mount(&race_server)
        .await;
    Mock::given(method("GET"))
        .and(path(reviewers_route()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{
                "id": CALLER_ID,
                "displayName": "Caller",
                "vote": 10,
                "isRequired": false
            }]
        })))
        .mount(&race_server)
        .await;

    let race_ops = operations(&race_server, "7.1");
    let raced = race_ops
        .vote_pull_request(VotePullRequestParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            vote: PullRequestVote::Approve,
            expected_source_commit: HEAD_OLD.to_string(),
        })
        .await
        .unwrap();
    assert_eq!(raced.write_outcome, PrWriteOutcome::Applied);
    assert!(raced.data.head_changed_after_vote);
    assert_eq!(raced.data.expected_source_commit, HEAD_OLD);
    assert_eq!(raced.data.observed_source_commit, HEAD_NEW);
    assert_eq!(raced.data.reviewer.vote, 10);
    let racing_puts = race_server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|r| r.method == "PUT")
        .count();
    assert_eq!(racing_puts, 1);
}

#[tokio::test]
async fn vote_refusals_group_identity_inactive_and_unknown_outcome() {
    // 1. Missing/blank connectionData identity -> IdentityUnavailable, 0 PUTs.
    let no_id_server = MockServer::start().await;
    mount_project(&no_id_server, "7.1", "Delivery").await;
    mount_repositories(
        &no_id_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/_apis/connectionData"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&no_id_server)
        .await;
    let ops = operations(&no_id_server, "7.1");
    let err = ops
        .vote_pull_request(VotePullRequestParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            vote: PullRequestVote::Approve,
            expected_source_commit: HEAD_OLD.to_string(),
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::IdentityUnavailable);
    assert_eq!(err.write_outcome, Some(PrWriteOutcome::NotApplied));

    // 2. Group container identity in PR reviewers -> AccessDenied, 0 PUTs.
    let group_server = MockServer::start().await;
    mount_project(&group_server, "7.1", "Delivery").await;
    mount_repositories(
        &group_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/_apis/connectionData"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authenticatedUser": { "id": GROUP_ID }
        })))
        .mount(&group_server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 42,
            "status": "active",
            "title": "Demo",
            "sourceRefName": "refs/heads/feature/vote",
            "lastMergeSourceCommit": { "commitId": HEAD_OLD },
            "reviewers": [{
                "id": GROUP_ID,
                "displayName": "Platform Team",
                "vote": 0,
                "isContainer": true
            }],
            "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
        })))
        .mount(&group_server)
        .await;
    let group_ops = operations(&group_server, "7.1");
    let group_err = group_ops
        .vote_pull_request(VotePullRequestParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            vote: PullRequestVote::Approve,
            expected_source_commit: HEAD_OLD.to_string(),
        })
        .await
        .unwrap_err();
    assert_eq!(group_err.reason, PrReason::AccessDenied);
    assert_eq!(group_err.write_outcome, Some(PrWriteOutcome::NotApplied));
    assert_eq!(
        group_server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|r| r.method == "PUT")
            .count(),
        0
    );

    // 3. Invalid SHA -> InvalidInput with zero network requests.
    let invalid_sha = group_ops
        .vote_pull_request(VotePullRequestParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            vote: PullRequestVote::Wait,
            expected_source_commit: "not-a-sha".to_string(),
        })
        .await
        .unwrap_err();
    assert_eq!(invalid_sha.reason, PrReason::InvalidInput);
    assert_eq!(invalid_sha.write_outcome, Some(PrWriteOutcome::NotApplied));

    // 4. 500 on PUT -> WriteOutcomeUnknown, dispatched once without retry.
    let fail_server = MockServer::start().await;
    mount_project(&fail_server, "7.1", "Delivery").await;
    mount_repositories(
        &fail_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/_apis/connectionData"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "authenticatedUser": { "id": CALLER_ID }
        })))
        .mount(&fail_server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 42,
            "status": "active",
            "title": "Demo",
            "sourceRefName": "refs/heads/feature/vote",
            "lastMergeSourceCommit": { "commitId": HEAD_OLD },
            "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
        })))
        .mount(&fail_server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/refs"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{ "name": "refs/heads/feature/vote", "objectId": HEAD_OLD }]
        })))
        .mount(&fail_server)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("{}/{CALLER_ID}", reviewers_route())))
        .respond_with(ResponseTemplate::new(500))
        .mount(&fail_server)
        .await;
    let fail_ops = operations(&fail_server, "7.1");
    let unknown = fail_ops
        .vote_pull_request(VotePullRequestParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            vote: PullRequestVote::Reject,
            expected_source_commit: HEAD_OLD.to_string(),
        })
        .await
        .unwrap_err();
    assert_eq!(unknown.reason, PrReason::WriteOutcomeUnknown);
    assert_eq!(unknown.write_outcome, Some(PrWriteOutcome::Unknown));
    assert_eq!(
        fail_server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|r| r.method == "PUT")
            .count(),
        1
    );
}
