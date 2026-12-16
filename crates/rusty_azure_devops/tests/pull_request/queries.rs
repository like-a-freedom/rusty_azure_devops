//! T02 search and inspection use cases against a loopback REST backend.

use rusty_azure_devops::domain::pull_request::{
    GetPullRequestParams, ListPullRequestsParams, PrReason, PullRequestStatusFilter,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::*;

const CREATOR: &str = "20000000-0000-4000-8000-000000000001";
const REVIEWER: &str = "20000000-0000-4000-8000-000000000002";
const SOURCE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const TARGET_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn pull_request(id: i64, repository: &str, description: Option<&str>) -> Value {
    let mut value = json!({
        "pullRequestId": id,
        "title": format!("Change {id}"),
        "status": "active",
        "isDraft": false,
        "sourceRefName": "refs/heads/feature/x",
        "targetRefName": "refs/heads/main",
        "creationDate": "2026-12-01T10:00:00Z",
        "createdBy": {"id": CREATOR, "displayName": "Ada", "uniqueName": "ada@example.invalid"},
        "repository": {
            "id": repository,
            "name": "web",
            "webUrl": "https://example.invalid/Delivery/_git/web",
            "project": {"id": PROJECT, "name": "Delivery"}
        },
        "lastMergeSourceCommit": {"commitId": SOURCE_SHA},
        "lastMergeTargetCommit": {"commitId": TARGET_SHA},
        "mergeStatus": "succeeded",
        "reviewers": [{
            "id": REVIEWER,
            "displayName": "Grace",
            "vote": 10,
            "isRequired": true
        }]
    });
    if let Some(description) = description {
        value["description"] = json!(description);
    }
    value
}

fn page(items: Vec<Value>) -> Value {
    json!({"count": items.len(), "value": items})
}

async fn mount_search(server: &MockServer, version: &str, scope: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(scope))
        .and(query_param("api-version", version))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

fn params() -> ListPullRequestsParams {
    ListPullRequestsParams {
        project: "Delivery".to_string(),
        ..Default::default()
    }
}

#[tokio::test]
async fn full_description() {
    let server = MockServer::start().await;
    mount_project(&server, "6.0", "Delivery").await;
    mount_repositories(&server, "6.0", repositories_page(vec![repo(REPO_A, "web")])).await;
    let long_text = "é".repeat(900);
    let route = format!("/{PROJECT}/_apis/git/pullrequests");
    // The default search must ask for active pull requests only.
    Mock::given(method("GET"))
        .and(path(route))
        .and(query_param("searchCriteria.status", "active"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(page(vec![pull_request(
                7,
                REPO_A,
                Some(&long_text),
            )])),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/7"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request(
            7,
            REPO_A,
            Some(&long_text),
        )))
        .mount(&server)
        .await;

    let operations = operations(&server, "6.0");
    let listed = operations
        .list_pull_requests(params())
        .await
        .expect("list pull requests");
    let preview = listed.items[0]
        .description_preview
        .clone()
        .expect("a preview");
    assert_eq!(preview.chars().count(), 400);
    assert_eq!(listed.items[0].description_truncated, Some(true));
    assert_eq!(
        listed.items[0].web_url.as_deref(),
        Some("https://example.invalid/Delivery/_git/web/pullrequest/7")
    );
    let requests = server.received_requests().await.unwrap_or_default();
    let default_status = requests
        .iter()
        .find(|request| request.url.path().ends_with("/git/pullrequests"))
        .and_then(|request| {
            request
                .url
                .query_pairs()
                .find(|(key, _)| key == "searchCriteria.status")
                .map(|(_, value)| value.to_string())
        })
        .expect("status criterion");
    assert_eq!(default_status, "active");

    let detail = operations
        .get_pull_request(GetPullRequestParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 7,
        })
        .await
        .expect("detail");
    assert_eq!(detail.description.as_deref(), Some(long_text.as_str()));
    assert_eq!(detail.source_commit_id.as_deref(), Some(SOURCE_SHA));
    assert_eq!(detail.target_commit_id.as_deref(), Some(TARGET_SHA));
    assert_eq!(detail.reviewers.len(), 1);
    assert_eq!(detail.reviewers[0].vote, 10);
    assert_eq!(detail.reviewers[0].is_required, Some(true));
    assert_eq!(detail.merge_status.as_deref(), Some("succeeded"));
}

#[tokio::test]
async fn filters_are_normalized_and_sent_once() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(
        &server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web"), repo(REPO_B, "api")]),
    )
    .await;
    mount_search(
        &server,
        "7.1",
        &format!("/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests"),
        page(vec![pull_request(3, REPO_A, None)]),
    )
    .await;
    let operations = operations(&server, "7.1");
    let result = operations
        .list_pull_requests(ListPullRequestsParams {
            repository: Some("web".to_string()),
            status: Some(PullRequestStatusFilter::All),
            creator_id: Some(CREATOR.to_ascii_uppercase()),
            reviewer_id: Some(REVIEWER.to_string()),
            source: Some("feature/x".to_string()),
            target: Some("refs/heads/main".to_string()),
            ..params()
        })
        .await
        .expect("filtered search");
    assert_eq!(result.items.len(), 1);
    assert!(result.items[0].description_preview.is_none());

    let requests = server.received_requests().await.unwrap_or_default();
    let search = requests
        .iter()
        .find(|request| request.url.path().ends_with("/pullrequests"))
        .expect("one search request");
    let pairs: std::collections::HashMap<String, String> = search
        .url
        .query_pairs()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    assert_eq!(pairs["searchCriteria.status"], "all");
    assert_eq!(pairs["searchCriteria.creatorId"], CREATOR);
    assert_eq!(pairs["searchCriteria.reviewerId"], REVIEWER);
    assert_eq!(
        pairs["searchCriteria.sourceRefName"],
        "refs/heads/feature/x"
    );
    assert_eq!(pairs["searchCriteria.targetRefName"], "refs/heads/main");
    assert_eq!(pairs["$skip"], "0");
    assert_eq!(pairs["$top"], "51");
}

#[tokio::test]
async fn second_page_uses_skip_and_a_scoped_cursor() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    let items: Vec<Value> = (1..=3).map(|id| pull_request(id, REPO_A, None)).collect();
    let route = format!("/{PROJECT}/_apis/git/pullrequests");
    Mock::given(method("GET"))
        .and(path(&route))
        .and(query_param("$skip", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(items.clone())))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(&route))
        .and(query_param("$skip", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![items[2].clone()])))
        .mount(&server)
        .await;
    let operations = operations(&server, "7.1");
    let first = operations
        .list_pull_requests(ListPullRequestsParams {
            limit: Some(2),
            ..params()
        })
        .await
        .expect("first page");
    assert_eq!(first.items.len(), 2);
    let cursor = first.next_cursor.expect("a next page exists");

    let second = operations
        .list_pull_requests(ListPullRequestsParams {
            limit: Some(2),
            cursor: Some(cursor.clone()),
            ..params()
        })
        .await
        .expect("second page");
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].pull_request_id, 3);
    assert!(second.next_cursor.is_none());

    // The cursor belongs to the active-only search and must not be replayed
    // against a different filter.
    let before = server.received_requests().await.unwrap_or_default().len();
    let refused = operations
        .list_pull_requests(ListPullRequestsParams {
            limit: Some(2),
            status: Some(PullRequestStatusFilter::All),
            cursor: Some(cursor),
            ..params()
        })
        .await
        .expect_err("cursor is bound to the filter");
    assert_eq!(refused.reason, PrReason::InvalidInput);
    let search_requests = server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .skip(before)
        .filter(|request| request.url.path().ends_with("/pullrequests"))
        .count();
    assert_eq!(search_requests, 0);
}

#[tokio::test]
async fn invalid_filters_never_reach_the_backend() {
    let server = MockServer::start().await;
    let operations = operations(&server, "7.1");
    for invalid in [
        ListPullRequestsParams {
            source: Some("refs/tags/v1".to_string()),
            ..params()
        },
        ListPullRequestsParams {
            target: Some("feature//x".to_string()),
            ..params()
        },
        ListPullRequestsParams {
            creator_id: Some("not-a-guid".to_string()),
            ..params()
        },
        ListPullRequestsParams {
            reviewer_id: Some("00000000-0000-0000-0000-000000000000".to_string()),
            ..params()
        },
        ListPullRequestsParams {
            limit: Some(101),
            ..params()
        },
    ] {
        let error = operations
            .list_pull_requests(invalid)
            .await
            .expect_err("invalid input");
        assert_eq!(error.reason, PrReason::InvalidInput);
    }
    let error = operations
        .get_pull_request(GetPullRequestParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 0,
        })
        .await
        .expect_err("zero id");
    assert_eq!(error.reason, PrReason::InvalidInput);
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty()
    );
}

#[tokio::test]
async fn pull_request_in_another_repository_is_refused() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(
        &server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web"), repo(REPO_B, "api")]),
    )
    .await;
    // The route is addressed to repository A but the body names repository B.
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/9"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request(9, REPO_B, None)))
        .mount(&server)
        .await;
    let error = operations(&server, "7.1")
        .get_pull_request(GetPullRequestParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 9,
        })
        .await
        .expect_err("scope mismatch");
    assert_eq!(error.reason, PrReason::ScopeUnverified);
}

#[tokio::test]
async fn missing_and_inaccessible_pull_requests_are_distinguished() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    for (id, status) in [(404, 404), (403, 403)] {
        Mock::given(method("GET"))
            .and(path(format!(
                "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/{id}"
            )))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
    }
    let operations = operations(&server, "7.1");
    let get = |id| GetPullRequestParams {
        project: "Delivery".to_string(),
        repository: "web".to_string(),
        pull_request_id: id,
    };
    assert_eq!(
        operations
            .get_pull_request(get(404))
            .await
            .unwrap_err()
            .reason,
        PrReason::NotFound
    );
    assert_eq!(
        operations
            .get_pull_request(get(403))
            .await
            .unwrap_err()
            .reason,
        PrReason::AccessDenied
    );
}

#[tokio::test]
async fn absent_values_stay_absent_and_forks_are_reported() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/5"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 5,
            "status": "completed",
            "repository": {"id": REPO_A},
            "forkSource": {"repository": {"id": REPO_B}},
            "completionOptions": {"mergeStrategy": "squash", "deleteSourceBranch": false}
        })))
        .mount(&server)
        .await;
    let detail = operations(&server, "7.1")
        .get_pull_request(GetPullRequestParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 5,
        })
        .await
        .expect("sparse record");
    assert!(detail.title.is_none());
    assert!(detail.description.is_none());
    assert!(detail.source_commit_id.is_none());
    assert!(detail.reviewers.is_empty());
    assert_eq!(detail.fork_source_repository_id.as_deref(), Some(REPO_B));
    assert_eq!(
        detail
            .completion_options
            .as_ref()
            .and_then(|options| options.merge_strategy.as_deref()),
        Some("squash")
    );
    let serialized = serde_json::to_value(&detail).expect("serialize");
    assert!(serialized.get("title").is_none(), "no nulls: {serialized}");
}
