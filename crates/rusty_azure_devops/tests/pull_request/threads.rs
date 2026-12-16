//! T06 review thread use cases against a loopback REST backend.

use rusty_azure_devops::domain::pull_request::{
    Anchor, AnchorSide, CreatePullRequestThreadParams, GetPullRequestThreadParams,
    ListPullRequestThreadsParams, PrReason, PrWriteOutcome, ThreadStatus,
    UpdatePullRequestThreadParams,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::*;

const AUTHOR: &str = "20000000-0000-4000-8000-000000000001";

fn pull_request(id: i64, status: &str) -> Value {
    json!({
        "pullRequestId": id,
        "title": "Add login",
        "status": status,
        "isDraft": false,
        "sourceRefName": "refs/heads/feature/login",
        "targetRefName": "refs/heads/main",
        "createdBy": {"id": AUTHOR, "displayName": "Ada"},
        "repository": {
            "id": REPO_A,
            "name": "web",
            "webUrl": "https://example.invalid/Delivery/_git/web",
            "project": {"id": PROJECT, "name": "Delivery"}
        },
        "reviewers": []
    })
}

fn comment(id: i64, parent: i64, content: &str, kind: &str, deleted: bool) -> Value {
    json!({
        "id": id,
        "parentCommentId": parent,
        "content": content,
        "commentType": kind,
        "author": {"id": AUTHOR, "displayName": "Ada", "uniqueName": "ada@example.invalid"},
        "publishedDate": "2026-12-16T10:00:00Z",
        "isDeleted": deleted
    })
}

fn thread(id: i64, status: &str, deleted: bool, comments: Vec<Value>) -> Value {
    json!({
        "id": id,
        "status": status,
        "isDeleted": deleted,
        "publishedDate": "2026-12-16T10:00:00Z",
        "lastUpdatedDate": "2026-12-16T10:05:00Z",
        "comments": comments
    })
}

async fn mount_pull_request(server: &MockServer, status: &str) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(pull_request(42, status)))
        .mount(server)
        .await;
}

async fn mount_threads(server: &MockServer, threads: Vec<Value>) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": threads.len(),
            "value": threads
        })))
        .mount(server)
        .await;
}

async fn mount_thread(server: &MockServer, thread_id: u32, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/{thread_id}"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn thread_requests(server: &MockServer) -> Vec<wiremock::Request> {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|request| request.url.path().contains("/threads"))
        .collect()
}

fn list_params(pull_request_id: u32) -> ListPullRequestThreadsParams {
    ListPullRequestThreadsParams {
        project: "Delivery".to_string(),
        repository: "web".to_string(),
        pull_request_id,
        ..Default::default()
    }
}

#[tokio::test]
async fn thread_root() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(thread(
            7,
            "active",
            false,
            vec![comment(1, 0, "Please add a test", "text", false)],
        )))
        .mount(&server)
        .await;

    let written = operations(&server, "7.1")
        .create_pull_request_thread(CreatePullRequestThreadParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            content: "Please add a test".to_string(),
            anchor: None,
        })
        .await
        .expect("started a thread");
    assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
    assert_eq!(written.data.id, 7);
    assert_eq!(written.data.status.as_deref(), Some("active"));
    assert_eq!(written.data.comments.len(), 1);
    assert_eq!(written.data.comments[0].parent_comment_id, 0);
    assert_eq!(
        written.data.comments[0].content.as_deref(),
        Some("Please add a test")
    );

    let requests = server.received_requests().await.unwrap_or_default();
    let post = requests
        .iter()
        .find(|request| request.method == wiremock::http::Method::POST)
        .expect("one POST");
    let body: Value = serde_json::from_slice(&post.body).expect("json body");
    assert_eq!(body["comments"][0]["parentCommentId"], 0);
    assert!(
        body.get("threadContext").is_none(),
        "a general thread has no anchor: {body}"
    );
    assert_eq!(body["comments"][0]["commentType"], "text");
    assert_eq!(body["status"], "active");
}

#[tokio::test]
async fn list_hides_deleted_threads_and_content() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_threads(
        &server,
        vec![
            thread(
                1,
                "active",
                false,
                vec![comment(1, 0, "Live", "text", false)],
            ),
            thread(
                2,
                "fixed",
                false,
                vec![comment(2, 0, "Resolved", "text", false)],
            ),
            thread(
                3,
                "active",
                true,
                vec![comment(3, 0, "Gone", "text", false)],
            ),
            thread(
                4,
                "active",
                false,
                vec![
                    comment(4, 0, "Root", "text", false),
                    comment(5, 4, "secret", "text", true),
                ],
            ),
        ],
    )
    .await;

    let operations = operations(&server, "7.1");
    let all = operations
        .list_pull_request_threads(list_params(42))
        .await
        .expect("threads");
    assert_eq!(all.items.len(), 3, "a fully deleted thread is omitted");
    assert_eq!(
        all.items.iter().map(|thread| thread.id).collect::<Vec<_>>(),
        vec![1, 2, 4]
    );
    let tombstone = all
        .items
        .iter()
        .find(|thread| thread.id == 4)
        .and_then(|thread| thread.comments.iter().find(|comment| comment.id == 5))
        .expect("deleted comment tombstone");
    assert!(tombstone.is_deleted == Some(true));
    assert_eq!(tombstone.parent_comment_id, 4, "the reply link is kept");
    assert!(tombstone.content.is_none(), "deleted content is hidden");

    let fixed = operations
        .list_pull_request_threads(ListPullRequestThreadsParams {
            status: Some(ThreadStatus::Fixed),
            ..list_params(42)
        })
        .await
        .expect("fixed threads");
    assert_eq!(fixed.items.len(), 1);
    assert_eq!(fixed.items[0].id, 2);

    let with_deleted = operations
        .list_pull_request_threads(ListPullRequestThreadsParams {
            include_deleted: Some(true),
            ..list_params(42)
        })
        .await
        .expect("with deleted");
    assert_eq!(with_deleted.items.len(), 4);
    let deleted_thread = with_deleted
        .items
        .iter()
        .find(|thread| thread.id == 3)
        .expect("the deleted thread is included on request");
    assert!(
        deleted_thread
            .comments
            .iter()
            .all(|comment| comment.content.is_none()),
        "include_deleted must not expose deleted content"
    );
}

#[tokio::test]
async fn list_pages_locally_and_binds_the_cursor() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_threads(
        &server,
        vec![
            thread(1, "active", false, vec![comment(1, 0, "a", "text", false)]),
            thread(2, "active", false, vec![comment(2, 0, "b", "text", false)]),
            thread(3, "active", false, vec![comment(3, 0, "c", "text", false)]),
        ],
    )
    .await;

    let operations = operations(&server, "7.1");
    let first = operations
        .list_pull_request_threads(ListPullRequestThreadsParams {
            limit: Some(2),
            ..list_params(42)
        })
        .await
        .expect("first page");
    assert_eq!(first.items.len(), 2);
    let cursor = first.next_cursor.expect("a next page exists");
    let second = operations
        .list_pull_request_threads(ListPullRequestThreadsParams {
            limit: Some(2),
            cursor: Some(cursor.clone()),
            ..list_params(42)
        })
        .await
        .expect("second page");
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].id, 3);
    assert!(second.next_cursor.is_none());

    let before = thread_requests(&server).await.len();
    let foreign = operations
        .list_pull_request_threads(ListPullRequestThreadsParams {
            limit: Some(2),
            cursor: Some(cursor),
            ..list_params(43)
        })
        .await
        .expect_err("the cursor belongs to another pull request");
    assert_eq!(foreign.reason, PrReason::InvalidInput);
    let requests = server.received_requests().await.unwrap_or_default();
    assert_eq!(
        thread_requests(&server).await.len(),
        before,
        "no thread read"
    );
    assert!(
        requests
            .iter()
            .all(|request| !request.url.path().contains("/pullRequests/43/")),
        "the foreign scope must not be read"
    );
}

#[tokio::test]
async fn get_thread_preserves_unknown_status_and_system_events() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_thread(
        &server,
        9,
        thread(
            9,
            "futureState",
            false,
            vec![
                comment(1, 0, "Please look", "text", false),
                comment(2, 1, "Status changed to fixed", "system", false),
                comment(3, 1, "removed", "text", true),
            ],
        ),
    )
    .await;

    let thread = operations(&server, "7.1")
        .get_pull_request_thread(GetPullRequestThreadParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            thread_id: 9,
        })
        .await
        .expect("thread");
    assert_eq!(thread.id, 9);
    assert_eq!(thread.status.as_deref(), Some("futureState"));
    assert_eq!(
        thread.comments[1].comment_type.as_deref(),
        Some("system"),
        "system events are preserved"
    );
    assert_eq!(
        thread.comments[1].content.as_deref(),
        Some("Status changed to fixed")
    );
    assert!(
        thread.comments[2].content.is_none(),
        "deleted content is hidden"
    );
    assert_eq!(thread.comments[2].parent_comment_id, 1);
}

#[tokio::test]
async fn get_thread_refuses_a_response_for_another_id() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_thread(
        &server,
        9,
        thread(10, "active", false, vec![comment(1, 0, "x", "text", false)]),
    )
    .await;

    let error = operations(&server, "7.1")
        .get_pull_request_thread(GetPullRequestThreadParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            thread_id: 9,
        })
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::UpstreamRejected);
}

#[tokio::test]
async fn create_requires_an_active_pull_request() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "completed").await;

    let error = operations(&server, "7.1")
        .create_pull_request_thread(CreatePullRequestThreadParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            content: "Please add a test".to_string(),
            anchor: None,
        })
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::InvalidTransition);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("not_applied")
    );
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .all(|request| request.method != wiremock::http::Method::POST)
    );
}

#[tokio::test]
async fn lost_thread_post_is_dispatched_once() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .create_pull_request_thread(CreatePullRequestThreadParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            content: "Please add a test".to_string(),
            anchor: None,
        })
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::WriteOutcomeUnknown);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("unknown")
    );
    assert!(
        error.hint.contains("threads"),
        "the hint names the recovery read: {}",
        error.hint
    );
    assert_eq!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|request| request.method == wiremock::http::Method::POST)
            .count(),
        1
    );
}

#[tokio::test]
async fn invalid_thread_inputs_never_reach_the_backend() {
    let server = MockServer::start().await;
    let operations = operations(&server, "7.1");
    for error in [
        operations
            .get_pull_request_thread(GetPullRequestThreadParams {
                project: "Delivery".to_string(),
                repository: "web".to_string(),
                pull_request_id: 42,
                thread_id: 0,
            })
            .await
            .unwrap_err(),
        operations
            .create_pull_request_thread(CreatePullRequestThreadParams {
                project: "Delivery".to_string(),
                repository: "web".to_string(),
                pull_request_id: 42,
                content: "   ".to_string(),
                anchor: None,
            })
            .await
            .unwrap_err(),
        operations
            .create_pull_request_thread(CreatePullRequestThreadParams {
                project: "Delivery".to_string(),
                repository: "web".to_string(),
                pull_request_id: 42,
                content: "é".repeat(10_001),
                anchor: None,
            })
            .await
            .unwrap_err(),
    ] {
        assert_eq!(error.reason, PrReason::InvalidInput);
    }
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty()
    );
}

fn transition_params(status: ThreadStatus) -> UpdatePullRequestThreadParams {
    UpdatePullRequestThreadParams {
        project: "Delivery".to_string(),
        repository: "web".to_string(),
        pull_request_id: 42,
        thread_id: 9,
        status,
    }
}

#[tokio::test]
async fn thread_transition() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread(
        &server,
        9,
        thread(
            9,
            "active",
            false,
            vec![comment(1, 0, "Root", "text", false)],
        ),
    )
    .await;
    let cases = [
        (ThreadStatus::Fixed, "fixed"),
        (ThreadStatus::Active, "active"),
        (ThreadStatus::WontFix, "wontFix"),
        (ThreadStatus::Closed, "closed"),
        (ThreadStatus::ByDesign, "byDesign"),
        (ThreadStatus::Pending, "pending"),
    ];
    for (_, token) in cases {
        Mock::given(method("PATCH"))
            .and(path(format!(
                "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9"
            )))
            .and(query_param("api-version", "7.1"))
            .and(wiremock::matchers::body_json(json!({"status": token})))
            .respond_with(ResponseTemplate::new(200).set_body_json(thread(
                9,
                token,
                false,
                vec![comment(1, 0, "Root", "text", false)],
            )))
            .mount(&server)
            .await;
    }

    let operations = operations(&server, "7.1");
    for (status, token) in cases {
        let written = operations
            .update_pull_request_thread(transition_params(status))
            .await
            .expect("transition");
        assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
        assert_eq!(written.data.id, 9);
        assert_eq!(written.data.status.as_deref(), Some(token));
    }

    let requests = server.received_requests().await.unwrap_or_default();
    let bodies: Vec<Value> = requests
        .iter()
        .filter(|request| request.method == wiremock::http::Method::PATCH)
        .map(|request| serde_json::from_slice(&request.body).expect("json body"))
        .collect();
    assert_eq!(bodies.len(), 6);
    assert_eq!(bodies[0], json!({"status": "fixed"}));
    assert_eq!(bodies[1], json!({"status": "active"}));
    assert!(
        bodies
            .iter()
            .all(|body| body.as_object().is_some_and(|object| object.len() == 1)),
        "the thread PATCH carries only status: {bodies:?}"
    );
}

#[tokio::test]
async fn deleted_thread_cannot_transition() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread(
        &server,
        9,
        thread(
            9,
            "active",
            true,
            vec![comment(1, 0, "Root", "text", false)],
        ),
    )
    .await;

    let error = operations(&server, "7.1")
        .update_pull_request_thread(transition_params(ThreadStatus::Fixed))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::InvalidTransition);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("not_applied")
    );
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .all(|request| request.method != wiremock::http::Method::PATCH)
    );
}

#[tokio::test]
async fn inactive_pull_request_cannot_transition() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "completed").await;

    let error = operations(&server, "7.1")
        .update_pull_request_thread(transition_params(ThreadStatus::Fixed))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::InvalidTransition);
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .all(|request| request.method != wiremock::http::Method::PATCH)
    );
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

#[tokio::test]
async fn thread_transition_with_sparse_response_is_unconfirmed() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread(
        &server,
        9,
        thread(
            9,
            "active",
            false,
            vec![comment(1, 0, "Root", "text", false)],
        ),
    )
    .await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9"
        )))
        .and(query_param("api-version", "7.1"))
        .and(wiremock::matchers::body_json(json!({"status": "fixed"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 9,
            "comments": [comment(1, 0, "Root", "text", false)]
        })))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .update_pull_request_thread(transition_params(ThreadStatus::Fixed))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::WriteResultUnavailable);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("applied")
    );
    assert_eq!(patch_count(&server).await, 1);
}

#[tokio::test]
async fn thread_transition_with_a_wrong_status_is_upstream_rejected() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread(
        &server,
        9,
        thread(
            9,
            "active",
            false,
            vec![comment(1, 0, "Root", "text", false)],
        ),
    )
    .await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9"
        )))
        .and(query_param("api-version", "7.1"))
        .and(wiremock::matchers::body_json(json!({"status": "fixed"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(thread(
            9,
            "active",
            false,
            vec![comment(1, 0, "Root", "text", false)],
        )))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .update_pull_request_thread(transition_params(ThreadStatus::Fixed))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::UpstreamRejected);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("applied")
    );
}

#[tokio::test]
async fn lost_thread_transition_is_dispatched_once() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread(
        &server,
        9,
        thread(
            9,
            "active",
            false,
            vec![comment(1, 0, "Root", "text", false)],
        ),
    )
    .await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .update_pull_request_thread(transition_params(ThreadStatus::Fixed))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::WriteOutcomeUnknown);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("unknown")
    );
    assert_eq!(patch_count(&server).await, 1);
}

#[tokio::test]
async fn renamed_anchor() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 2,
            "value": [{"id": 1}, {"id": 2}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations/2/changes"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [{
                "changeTrackingId": 8,
                "changeType": "rename",
                "item": {"path": "/new.rs", "objectId": "2222222222222222222222222222222222222222"},
                "originalPath": "/old.rs",
                "originalObjectId": "1111111111111111111111111111111111111111"
            }],
            "nextSkip": 0,
            "nextTop": 0
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(thread(
            70,
            "active",
            false,
            vec![comment(1, 0, "Inline note", "text", false)],
        )))
        .mount(&server)
        .await;

    let ops = operations(&server, "7.1");
    let left_thread = ops
        .create_pull_request_thread(CreatePullRequestThreadParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            content: "Old name note".to_string(),
            anchor: Some(Anchor {
                iteration: 2,
                compare_to: 0,
                change_tracking_id: 8,
                path: "/old.rs".to_string(),
                side: AnchorSide::Left,
                start_line: 3,
                start_offset: 1,
                end_line: 3,
                end_offset: 10,
            }),
        })
        .await
        .expect("left anchor on renamed file");
    assert_eq!(left_thread.data.id, 70);

    let right_thread = ops
        .create_pull_request_thread(CreatePullRequestThreadParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            content: "New name note".to_string(),
            anchor: Some(Anchor {
                iteration: 2,
                compare_to: 1,
                change_tracking_id: 8,
                path: "/new.rs".to_string(),
                side: AnchorSide::Right,
                start_line: 5,
                start_offset: 2,
                end_line: 6,
                end_offset: 4,
            }),
        })
        .await
        .expect("right anchor on renamed file");
    assert_eq!(right_thread.data.id, 70);

    let posts: Vec<Value> = thread_requests(&server)
        .await
        .into_iter()
        .filter(|request| request.method == wiremock::http::Method::POST)
        .map(|request| serde_json::from_slice(&request.body).expect("post json"))
        .collect();
    assert_eq!(posts.len(), 2);
    let left = &posts[0]["threadContext"];
    let right = &posts[1]["threadContext"];
    assert_eq!(left["filePath"], "/old.rs");
    assert_eq!(left["leftFileStart"], json!({"line": 3, "offset": 1}));
    assert_eq!(left["leftFileEnd"], json!({"line": 3, "offset": 10}));
    assert!(left.get("rightFileStart").is_none());
    assert_eq!(right["filePath"], "/new.rs");
    assert_eq!(right["rightFileStart"], json!({"line": 5, "offset": 2}));
    assert_eq!(right["rightFileEnd"], json!({"line": 6, "offset": 4}));
    assert!(right.get("leftFileStart").is_none());
    assert_eq!(
        posts[0]["pullRequestThreadContext"],
        json!({
            "changeTrackingId": 8,
            "iterationContext": {"firstComparingIteration": 2, "secondComparingIteration": 2}
        })
    );
    assert_eq!(
        posts[1]["pullRequestThreadContext"],
        json!({
            "changeTrackingId": 8,
            "iterationContext": {"firstComparingIteration": 1, "secondComparingIteration": 2}
        })
    );

    // A stale iteration must be refused before any POST is sent.
    let stale_err = ops
        .create_pull_request_thread(CreatePullRequestThreadParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            content: "Stale".to_string(),
            anchor: Some(Anchor {
                iteration: 1,
                compare_to: 0,
                change_tracking_id: 8,
                path: "/new.rs".to_string(),
                side: AnchorSide::Right,
                start_line: 1,
                start_offset: 1,
                end_line: 1,
                end_offset: 2,
            }),
        })
        .await
        .unwrap_err();
    assert_eq!(stale_err.reason, PrReason::StaleAnchor);
    assert_eq!(stale_err.write_outcome, Some(PrWriteOutcome::NotApplied));
    let stale_posts = thread_requests(&server)
        .await
        .into_iter()
        .filter(|request| request.method == wiremock::http::Method::POST)
        .count()
        - 2;
    assert_eq!(stale_posts, 0);
}

#[tokio::test]
async fn anchor_rejects_missing_offset_and_unordered_positions_locally() {
    let server = MockServer::start().await;
    let ops = operations(&server, "7.1");
    let base = Anchor {
        iteration: 1,
        compare_to: 0,
        change_tracking_id: 1,
        path: "/a.rs".to_string(),
        side: AnchorSide::Right,
        start_line: 4,
        start_offset: 3,
        end_line: 4,
        end_offset: 8,
    };
    let bad_anchors = [
        Anchor {
            start_offset: 0,
            ..base.clone()
        },
        Anchor {
            end_offset: 0,
            ..base.clone()
        },
        Anchor {
            start_line: 0,
            ..base.clone()
        },
        Anchor {
            end_line: 3,
            ..base.clone()
        },
        Anchor {
            end_offset: 2,
            ..base.clone()
        },
        Anchor {
            compare_to: 1,
            ..base
        },
    ];
    for anchor in bad_anchors {
        let error = ops
            .create_pull_request_thread(CreatePullRequestThreadParams {
                project: "Delivery".to_string(),
                repository: "web".to_string(),
                pull_request_id: 42,
                content: "Check range".to_string(),
                anchor: Some(anchor),
            })
            .await
            .unwrap_err();
        assert_eq!(error.reason, PrReason::InvalidInput);
        assert_eq!(error.write_outcome, Some(PrWriteOutcome::NotApplied));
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
async fn add_delete_and_path_mismatch_reject_unavailable_side_before_post() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{"id": 1}]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations/1/changes"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [
                {
                    "changeTrackingId": 10,
                    "changeType": "add",
                    "item": {"path": "/added.rs", "objectId": "1111111111111111111111111111111111111111"}
                },
                {
                    "changeTrackingId": 11,
                    "changeType": "delete",
                    "item": {"path": "/deleted.rs", "objectId": "2222222222222222222222222222222222222222"}
                }
            ],
            "nextSkip": 0,
            "nextTop": 0
        })))
        .mount(&server)
        .await;

    let ops = operations(&server, "7.1");
    for anchor in [
        // Left side is unavailable on add.
        Anchor {
            iteration: 1,
            compare_to: 0,
            change_tracking_id: 10,
            path: "/added.rs".to_string(),
            side: AnchorSide::Left,
            start_line: 1,
            start_offset: 1,
            end_line: 1,
            end_offset: 2,
        },
        // Right side is unavailable on delete.
        Anchor {
            iteration: 1,
            compare_to: 0,
            change_tracking_id: 11,
            path: "/deleted.rs".to_string(),
            side: AnchorSide::Right,
            start_line: 1,
            start_offset: 1,
            end_line: 1,
            end_offset: 2,
        },
        // Path does not match the change's path.
        Anchor {
            iteration: 1,
            compare_to: 0,
            change_tracking_id: 10,
            path: "/other.rs".to_string(),
            side: AnchorSide::Right,
            start_line: 1,
            start_offset: 1,
            end_line: 1,
            end_offset: 2,
        },
    ] {
        let error = ops
            .create_pull_request_thread(CreatePullRequestThreadParams {
                project: "Delivery".to_string(),
                repository: "web".to_string(),
                pull_request_id: 42,
                content: "Mismatch".to_string(),
                anchor: Some(anchor),
            })
            .await
            .unwrap_err();
        assert_eq!(error.reason, PrReason::InvalidInput);
        assert_eq!(error.write_outcome, Some(PrWriteOutcome::NotApplied));
    }

    let posts = thread_requests(&server)
        .await
        .into_iter()
        .filter(|request| request.method == wiremock::http::Method::POST)
        .count();
    assert_eq!(posts, 0);
}

#[tokio::test]
async fn moved_thread_readback_preserves_updated_context_after_push() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_thread(
        &server,
        70,
        json!({
            "id": 70,
            "status": "active",
            "isDeleted": false,
            "threadContext": {
                "filePath": "/moved.rs",
                "rightFileStart": {"line": 12, "offset": 1},
                "rightFileEnd": {"line": 12, "offset": 9}
            },
            "pullRequestThreadContext": {
                "changeTrackingId": 8,
                "iterationContext": {
                    "firstComparingIteration": 1,
                    "secondComparingIteration": 3
                }
            },
            "comments": [comment(1, 0, "Inline note", "text", false)]
        }),
    )
    .await;

    let readback = operations(&server, "7.1")
        .get_pull_request_thread(GetPullRequestThreadParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            thread_id: 70,
        })
        .await
        .expect("moved thread readback");
    let ctx = readback.thread_context.expect("thread context");
    assert_eq!(ctx.file_path.as_deref(), Some("/moved.rs"));
    assert_eq!(
        ctx.right_file_start.map(|p| (p.line, p.offset)),
        Some((12, 1))
    );
    let tracking = readback
        .pull_request_thread_context
        .expect("pull request thread context");
    assert_eq!(tracking.change_tracking_id, Some(8));
    assert_eq!(tracking.first_comparing_iteration, Some(1));
    assert_eq!(tracking.second_comparing_iteration, Some(3));
}

#[tokio::test]
async fn unsupported_iterations_profile_refuses_inline_anchor_without_post() {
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
            "status": "active",
            "supportsIterations": false,
            "repository": {"id": REPO_A, "project": {"id": PROJECT, "name": "Delivery"}}
        })))
        .mount(&server)
        .await;

    let error = operations(&server, "6.0")
        .create_pull_request_thread(CreatePullRequestThreadParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            content: "Inline".to_string(),
            anchor: Some(Anchor {
                iteration: 1,
                compare_to: 0,
                change_tracking_id: 1,
                path: "/a.rs".to_string(),
                side: AnchorSide::Right,
                start_line: 1,
                start_offset: 1,
                end_line: 1,
                end_offset: 2,
            }),
        })
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::UnsupportedOperation);
    assert_eq!(error.write_outcome, Some(PrWriteOutcome::NotApplied));
    let posts = thread_requests(&server)
        .await
        .into_iter()
        .filter(|request| request.method == wiremock::http::Method::POST)
        .count();
    assert_eq!(posts, 0);
}
