//! T12 reviewer assignment tests against a loopback REST backend.

use rusty_azure_devops::domain::pull_request::{
    AddPullRequestReviewerParams, ListPullRequestReviewersParams, PrReason, PrWriteOutcome,
    RemovePullRequestReviewerParams,
};
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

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
