//! T09 commits, iterations and iteration changes against a loopback backend.

use rusty_azure_devops::PrScope;
use rusty_azure_devops::domain::pull_request::{
    ListPullRequestChangesParams, ListPullRequestCommitsParams, ListPullRequestIterationsParams,
    PrReason,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::*;

const BASE: &str = "1111111111111111111111111111111111111111";
const SOURCE: &str = "2222222222222222222222222222222222222222";
const TARGET: &str = "3333333333333333333333333333333333333333";
const OLD: &str = "4444444444444444444444444444444444444444";
const NEW: &str = "5555555555555555555555555555555555555555";

fn page(items: Vec<Value>) -> Value {
    json!({"count": items.len(), "value": items})
}

fn iterations_route() -> String {
    format!("/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations")
}

fn changes_route() -> String {
    format!("/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations/2/changes")
}

fn commits_route() -> String {
    format!("/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/commits")
}

async fn mount_iterations(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(iterations_route()))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![json!({
            "id": 2,
            "sourceRefCommit": {"commitId": SOURCE},
            "targetRefCommit": {"commitId": TARGET},
            "commonRefCommit": {"commitId": BASE},
            "createdDate": "2026-12-16T10:00:00Z",
            "reason": "push"
        })])))
        .mount(server)
        .await;
}

async fn mount_change_pages(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(changes_route()))
        .and(query_param("api-version", "7.1"))
        .and(query_param("$skip", "0"))
        .and(query_param("$top", "100"))
        .and(query_param("$compareTo", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [{
                "changeTrackingId": 1,
                "changeType": "edit",
                "item": {"path": "/src/a.cs", "objectId": NEW}
            }],
            "nextSkip": 2,
            "nextTop": 1
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(changes_route()))
        .and(query_param("api-version", "7.1"))
        .and(query_param("$skip", "2"))
        .and(query_param("$top", "1"))
        .and(query_param("$compareTo", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [{
                "changeTrackingId": 8,
                "changeType": "rename",
                "item": {"path": "/src/new.cs", "objectId": NEW},
                "originalPath": "/src/old.cs",
                "originalObjectId": OLD
            }],
            "nextSkip": 0,
            "nextTop": 0
        })))
        .mount(server)
        .await;
}

fn changes_params() -> ListPullRequestChangesParams {
    ListPullRequestChangesParams {
        project: "Delivery".to_string(),
        repository: "web".to_string(),
        pull_request_id: 42,
        iteration: 2,
        compare_to: None,
        ..Default::default()
    }
}

#[tokio::test]
async fn iteration_pages() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_iterations(&server).await;
    mount_change_pages(&server).await;

    let operations = operations(&server, "7.1");
    let iterations = operations
        .list_pull_request_iterations(ListPullRequestIterationsParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            ..Default::default()
        })
        .await
        .expect("iterations");
    assert_eq!(iterations.items.len(), 1);
    let base = iterations.items[0]
        .common_commit_id
        .clone()
        .expect("a common base");
    assert_eq!(base, BASE);

    let changes = operations
        .list_pull_request_changes(changes_params())
        .await
        .expect("changes");
    assert_eq!(changes.items.len(), 2);
    let rename = &changes.items[1];
    assert_eq!(rename.change_tracking_id, 8);
    assert_eq!(rename.old_path.as_deref(), Some("/src/old.cs"));
    assert_eq!(rename.new_path.as_deref(), Some("/src/new.cs"));
    assert_eq!(rename.old_object_id.as_deref(), Some(OLD));
    assert_eq!(rename.new_object_id.as_deref(), Some(NEW));

    let requests = server.received_requests().await.unwrap_or_default();
    let mut skips: Vec<String> = requests
        .iter()
        .filter(|request| request.url.path().ends_with("/changes"))
        .map(|request| {
            request
                .url
                .query_pairs()
                .find(|(key, _)| key == "$skip")
                .map(|(_, value)| value.to_string())
                .expect("a skip")
        })
        .collect();
    skips.sort();
    let next_skip = 2;
    assert_eq!(skips, vec!["0".to_string(), next_skip.to_string()]);
    let second_skip = skips[1].parse::<u32>().expect("skip number");
    assert_eq!(second_skip, next_skip);
}

#[tokio::test]
async fn find_change_matches_on_the_last_page() {
    let server = MockServer::start().await;
    mount_change_pages(&server).await;
    let scope = PrScope {
        project_id: PROJECT.to_string(),
        repository_id: REPO_A.to_string(),
        pull_request_id: 42,
    };
    let change = operations(&server, "7.1")
        .find_change(&scope, 2, 0, 8)
        .await
        .expect("change on the last page");
    assert_eq!(change.change_tracking_id, 8);
    assert_eq!(change.change_type.as_deref(), Some("rename"));

    let missing = operations(&server, "7.1")
        .find_change(&scope, 2, 0, 99)
        .await
        .unwrap_err();
    assert_eq!(missing.reason, PrReason::NotFound);
}

#[tokio::test]
async fn commits_are_mapped_and_validated() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(commits_route()))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![json!({
            "commitId": SOURCE,
            "author": {"name": "Ada", "email": "ada@example.invalid", "date": "2026-12-16T10:00:00Z"},
            "committer": {"name": "Ada", "email": "ada@example.invalid"},
            "comment": "Subject line\n\nBody text",
            "url": "https://example.invalid/commit"
        })])))
        .mount(&server)
        .await;

    let commits = operations(&server, "7.1")
        .list_pull_request_commits(ListPullRequestCommitsParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            ..Default::default()
        })
        .await
        .expect("commits");
    assert_eq!(commits.items.len(), 1);
    assert_eq!(commits.items[0].commit_id, SOURCE);
    assert_eq!(commits.items[0].subject.as_deref(), Some("Subject line"));
    assert_eq!(
        commits.items[0]
            .author
            .as_ref()
            .and_then(|author| author.name.as_deref()),
        Some("Ada")
    );
    assert_eq!(
        commits.items[0].comment.as_deref(),
        Some("Subject line\n\nBody text")
    );
}

#[tokio::test]
async fn invalid_commit_and_change_values_are_refused() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(commits_route()))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![json!({
            "commitId": "not-a-sha"
        })])))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .list_pull_request_commits(ListPullRequestCommitsParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::UpstreamRejected);
}

#[tokio::test]
async fn changes_reject_a_nonadvancing_cursor() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(changes_route()))
        .and(query_param("api-version", "7.1"))
        .and(query_param("$skip", "0"))
        .and(query_param("$top", "100"))
        .and(query_param("$compareTo", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [{
                "changeTrackingId": 1,
                "changeType": "edit",
                "item": {"path": "/src/a.cs", "objectId": NEW}
            }],
            "nextSkip": 0,
            "nextTop": 100
        })))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .list_pull_request_changes(changes_params())
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::UpstreamRejected);
}

#[tokio::test]
async fn comparison_must_be_earlier_than_the_iteration() {
    let server = MockServer::start().await;
    let error = operations(&server, "7.1")
        .list_pull_request_changes(ListPullRequestChangesParams {
            iteration: 2,
            compare_to: Some(2),
            ..changes_params()
        })
        .await
        .unwrap_err();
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
async fn commits_page_locally_with_a_bound_cursor() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(commits_route()))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![
            json!({"commitId": SOURCE, "comment": "one"}),
            json!({"commitId": TARGET, "comment": "two"}),
        ])))
        .mount(&server)
        .await;

    let operations = operations(&server, "7.1");
    let first = operations
        .list_pull_request_commits(ListPullRequestCommitsParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            limit: Some(1),
            ..Default::default()
        })
        .await
        .expect("first page");
    assert_eq!(first.items.len(), 1);
    let cursor = first.next_cursor.expect("a next page");
    let second = operations
        .list_pull_request_commits(ListPullRequestCommitsParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            limit: Some(1),
            cursor: Some(cursor),
        })
        .await
        .expect("second page");
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].commit_id, TARGET);
    assert!(second.next_cursor.is_none());
}

#[tokio::test]
async fn changes_reject_shrinking_top_or_incomplete_cursor() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(changes_route()))
        .and(query_param("api-version", "7.1"))
        .and(query_param("$skip", "0"))
        .and(query_param("$top", "100"))
        .and(query_param("$compareTo", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [{
                "changeTrackingId": 1,
                "changeType": "edit",
                "item": {"path": "/src/a.cs", "objectId": NEW}
            }],
            "nextSkip": 0,
            "nextTop": 50
        })))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .list_pull_request_changes(changes_params())
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::UpstreamRejected);

    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(changes_route()))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [],
            "nextSkip": 2
        })))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .list_pull_request_changes(changes_params())
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::UpstreamRejected);
}

#[tokio::test]
async fn deleted_files_and_folder_entries_map_paths_and_ids() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(changes_route()))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [
                {
                    "changeTrackingId": 0,
                    "changeType": "add",
                    "item": {"path": "/src/newdir", "isFolder": true}
                },
                {
                    "changeTrackingId": 5,
                    "changeType": "delete",
                    "item": {"path": "/src/removed.rs", "objectId": OLD}
                }
            ]
        })))
        .mount(&server)
        .await;

    let changes = operations(&server, "7.1")
        .list_pull_request_changes(changes_params())
        .await
        .expect("changes");
    assert_eq!(changes.items.len(), 2);
    assert!(changes.items[0].is_folder);
    assert_eq!(changes.items[0].change_tracking_id, 0);
    let deleted = &changes.items[1];
    assert_eq!(deleted.change_type.as_deref(), Some("delete"));
    assert_eq!(deleted.old_path.as_deref(), Some("/src/removed.rs"));
    assert!(deleted.new_path.is_none());
    assert_eq!(deleted.old_object_id.as_deref(), Some(OLD));
    assert!(deleted.new_object_id.is_none());
}

#[tokio::test]
async fn absent_iteration_support_reports_unsupported_operation() {
    let server = MockServer::start().await;
    mount_project(&server, "6.0", "Delivery").await;
    mount_repositories(&server, "6.0", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(iterations_route()))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(changes_route()))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 42,
            "status": "active",
            "supportsIterations": false,
            "repository": {"id": REPO_A, "project": {"id": PROJECT, "name": "Delivery"}}
        })))
        .mount(&server)
        .await;

    let operations = operations(&server, "6.0");
    let iterations_err = operations
        .list_pull_request_iterations(ListPullRequestIterationsParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(iterations_err.reason, PrReason::UnsupportedOperation);

    let changes_err = operations
        .list_pull_request_changes(changes_params())
        .await
        .unwrap_err();
    assert_eq!(changes_err.reason, PrReason::UnsupportedOperation);
}

#[tokio::test]
async fn server_change_entries_with_both_ids_and_nested_original_object_id() {
    let server = MockServer::start().await;
    mount_project(&server, "6.0", "Delivery").await;
    mount_repositories(&server, "6.0", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(changes_route()))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [{
                "changeTrackingId": 1,
                "changeId": 1,
                "item": {
                    "objectId": NEW,
                    "originalObjectId": OLD,
                    "path": "/build_general_RCM.ps1"
                },
                "changeType": "edit"
            }]
        })))
        .mount(&server)
        .await;

    let page = operations(&server, "6.0")
        .list_pull_request_changes(changes_params())
        .await
        .expect("on-prem changeEntries should deserialize cleanly");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].change_tracking_id, 1);
    assert_eq!(
        page.items[0].new_path.as_deref(),
        Some("/build_general_RCM.ps1")
    );
    assert_eq!(page.items[0].new_object_id.as_deref(), Some(NEW));
    assert_eq!(page.items[0].old_object_id.as_deref(), Some(OLD));
}
