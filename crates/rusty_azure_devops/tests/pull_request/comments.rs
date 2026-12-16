//! T07 comment moderation use cases against a loopback REST backend.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rusty_azure_devops::domain::pull_request::{
    DeletePullRequestCommentParams, PrReason, PrWriteOutcome, ReplyPullRequestCommentParams,
    UpdatePullRequestCommentParams,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::*;

const AUTHOR: &str = "20000000-0000-4000-8000-000000000001";
const OTHER: &str = "20000000-0000-4000-8000-000000000002";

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

fn comment(id: i64, parent: i64, content: &str, kind: &str, deleted: bool, author: &str) -> Value {
    json!({
        "id": id,
        "parentCommentId": parent,
        "content": content,
        "commentType": kind,
        "author": {"id": author, "displayName": "Ada", "uniqueName": "ada@example.invalid"},
        "publishedDate": "2026-12-16T10:00:00Z",
        "isDeleted": deleted
    })
}

fn thread(id: i64, comments: Vec<Value>) -> Value {
    json!({
        "id": id,
        "status": "active",
        "isDeleted": false,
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

async fn mount_thread_once(server: &MockServer, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn mount_thread_sequence(server: &MockServer, first: Value, second: ResponseTemplate) {
    let calls = Arc::new(AtomicUsize::new(0));
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(move |_request: &wiremock::Request| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                ResponseTemplate::new(200).set_body_json(first.clone())
            } else {
                second.clone()
            }
        })
        .mount(server)
        .await;
}

async fn mount_connection_data(server: &MockServer, body: Value) {
    Mock::given(method("GET"))
        .and(path("/_apis/connectionData"))
        .and(query_param("api-version", "7.1-preview.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

fn authenticated(user: &str) -> Value {
    json!({"authenticatedUser": {"id": user, "displayName": "Ada"}})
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

fn reply_params(parent_comment_id: u32, content: &str) -> ReplyPullRequestCommentParams {
    ReplyPullRequestCommentParams {
        project: "Delivery".to_string(),
        repository: "web".to_string(),
        pull_request_id: 42,
        thread_id: 9,
        parent_comment_id,
        content: content.to_string(),
    }
}

fn update_params(comment_id: u32, content: &str) -> UpdatePullRequestCommentParams {
    UpdatePullRequestCommentParams {
        project: "Delivery".to_string(),
        repository: "web".to_string(),
        pull_request_id: 42,
        thread_id: 9,
        comment_id,
        content: content.to_string(),
    }
}

fn delete_params(comment_id: u32, confirm: bool) -> DeletePullRequestCommentParams {
    DeletePullRequestCommentParams {
        project: "Delivery".to_string(),
        repository: "web".to_string(),
        pull_request_id: 42,
        thread_id: 9,
        comment_id,
        confirm: Some(confirm),
    }
}

fn discussion_thread() -> Value {
    thread(
        9,
        vec![
            comment(1, 0, "Root", "text", false, AUTHOR),
            comment(5, 1, "Status changed", "system", false, AUTHOR),
            comment(7, 1, "Parent", "text", false, AUTHOR),
            comment(8, 1, "Mine", "text", false, AUTHOR),
            comment(9, 1, "Theirs", "text", false, OTHER),
            comment(10, 1, "Gone", "text", true, AUTHOR),
        ],
    )
}

#[tokio::test]
async fn reply_once() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread_once(&server, discussion_thread()).await;
    mount_connection_data(&server, authenticated(AUTHOR)).await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9/comments"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    let operations = operations(&server, "7.1");
    let error = operations
        .reply_pull_request_comment(reply_params(7, "Thanks"))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::WriteOutcomeUnknown);
    let requests = server.received_requests().await.unwrap_or_default();
    let post = requests
        .iter()
        .find(|request| request.method == wiremock::http::Method::POST)
        .expect("one POST");
    let body: Value = serde_json::from_slice(&post.body).expect("json body");
    assert_eq!(body["parentCommentId"], 7);
    assert_eq!(body["content"], "Thanks");
    assert_eq!(body["commentType"], "text");
    assert!(
        body.get("status").is_none(),
        "a reply never changes the thread status: {body}"
    );
    let lost_reply_posts = count(&server, wiremock::http::Method::POST).await;
    assert_eq!(lost_reply_posts, 1);

    let foreign = operations
        .update_pull_request_comment(update_params(9, "hacked"))
        .await
        .unwrap_err();
    assert_eq!(foreign.reason, PrReason::AccessDenied);
    let foreign_edits = count(&server, wiremock::http::Method::PATCH).await;
    assert_eq!(foreign_edits, 0);
}

#[tokio::test]
async fn reply_requires_a_live_text_parent_in_the_thread() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread_once(&server, discussion_thread()).await;

    let operations = operations(&server, "7.1");
    for (parent, reason) in [
        (99, PrReason::NotFound),
        (5, PrReason::InvalidTransition),
        (10, PrReason::InvalidTransition),
    ] {
        let error = operations
            .reply_pull_request_comment(reply_params(parent, "Thanks"))
            .await
            .unwrap_err();
        assert_eq!(error.reason, reason, "parent {parent}");
        assert_eq!(
            error.write_outcome.map(PrWriteOutcome::as_str),
            Some("not_applied")
        );
    }
    assert_eq!(count(&server, wiremock::http::Method::POST).await, 0);
}

#[tokio::test]
async fn update_patches_content_only_and_checks_ownership() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread_once(&server, discussion_thread()).await;
    mount_connection_data(&server, authenticated(AUTHOR)).await;
    Mock::given(method("PATCH"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9/comments/8"
        )))
        .and(query_param("api-version", "7.1"))
        .and(wiremock::matchers::body_json(json!({"content": "Updated"})))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(comment(8, 1, "Updated", "text", false, AUTHOR)),
        )
        .mount(&server)
        .await;

    let operations = operations(&server, "7.1");
    let written = operations
        .update_pull_request_comment(update_params(8, "Updated"))
        .await
        .expect("edited");
    assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
    assert_eq!(written.data.id, 8);
    assert_eq!(written.data.content.as_deref(), Some("Updated"));
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 1);

    for (comment_id, reason) in [
        (9, PrReason::AccessDenied),
        (5, PrReason::InvalidTransition),
        (10, PrReason::InvalidTransition),
    ] {
        let error = operations
            .update_pull_request_comment(update_params(comment_id, "Nope"))
            .await
            .unwrap_err();
        assert_eq!(error.reason, reason, "comment {comment_id}");
    }
    assert_eq!(
        count(&server, wiremock::http::Method::PATCH).await,
        1,
        "refused edits never PATCH"
    );
}

#[tokio::test]
async fn missing_identity_is_refused_before_the_patch() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread_once(&server, discussion_thread()).await;
    mount_connection_data(&server, json!({})).await;

    let error = operations(&server, "7.1")
        .update_pull_request_comment(update_params(8, "Updated"))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::IdentityUnavailable);
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 0);
}

#[tokio::test]
async fn delete_requires_confirmation_and_ownership() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread_once(&server, discussion_thread()).await;
    mount_connection_data(&server, authenticated(AUTHOR)).await;

    let operations = operations(&server, "7.1");
    let unconfirmed = operations
        .delete_pull_request_comment(delete_params(8, false))
        .await
        .unwrap_err();
    assert_eq!(unconfirmed.reason, PrReason::ConfirmationRequired);
    assert!(
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty(),
        "an unconfirmed delete must not touch the server"
    );

    let foreign = operations
        .delete_pull_request_comment(delete_params(9, true))
        .await
        .unwrap_err();
    assert_eq!(foreign.reason, PrReason::AccessDenied);
    assert_eq!(count(&server, wiremock::http::Method::DELETE).await, 0);
}

#[tokio::test]
async fn confirmed_delete_acknowledges_a_tombstone() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread_sequence(
        &server,
        discussion_thread(),
        ResponseTemplate::new(200).set_body_json(thread(
            9,
            vec![
                comment(1, 0, "Root", "text", false, AUTHOR),
                comment(8, 1, "Mine", "text", true, AUTHOR),
            ],
        )),
    )
    .await;
    mount_connection_data(&server, authenticated(AUTHOR)).await;
    Mock::given(method("DELETE"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9/comments/8"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let written = operations(&server, "7.1")
        .delete_pull_request_comment(delete_params(8, true))
        .await
        .expect("deleted");
    assert_eq!(written.write_outcome, PrWriteOutcome::Applied);
    assert_eq!(written.data.thread_id, 9);
    assert_eq!(written.data.comment_id, 8);
    assert!(written.data.deleted);
    assert_eq!(written.data.tombstone_retained, Some(true));
    assert_eq!(count(&server, wiremock::http::Method::DELETE).await, 1);
}

#[tokio::test]
async fn confirmed_delete_tolerates_a_missing_thread_on_readback() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread_sequence(&server, discussion_thread(), ResponseTemplate::new(404)).await;
    mount_connection_data(&server, authenticated(AUTHOR)).await;
    Mock::given(method("DELETE"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9/comments/8"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let written = operations(&server, "7.1")
        .delete_pull_request_comment(delete_params(8, true))
        .await
        .expect("deleted with the thread");
    assert_eq!(written.data.tombstone_retained, Some(false));
}

#[tokio::test]
async fn lost_delete_is_dispatched_once() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread_once(&server, discussion_thread()).await;
    mount_connection_data(&server, authenticated(AUTHOR)).await;
    Mock::given(method("DELETE"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9/comments/8"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .delete_pull_request_comment(delete_params(8, true))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::WriteOutcomeUnknown);
    assert_eq!(count(&server, wiremock::http::Method::DELETE).await, 1);
}

#[tokio::test]
async fn invalid_comment_inputs_never_reach_the_backend() {
    let server = MockServer::start().await;
    let operations = operations(&server, "7.1");
    for error in [
        operations
            .reply_pull_request_comment(reply_params(0, "Thanks"))
            .await
            .unwrap_err(),
        operations
            .reply_pull_request_comment(reply_params(7, "   "))
            .await
            .unwrap_err(),
        operations
            .update_pull_request_comment(update_params(0, "Updated"))
            .await
            .unwrap_err(),
        operations
            .delete_pull_request_comment(delete_params(0, true))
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

#[tokio::test]
async fn reply_response_must_answer_the_requested_parent() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread_once(&server, discussion_thread()).await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/threads/9/comments"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(comment(11, 999, "Thanks", "text", false, AUTHOR)),
        )
        .mount(&server)
        .await;

    let error = operations(&server, "7.1")
        .reply_pull_request_comment(reply_params(7, "Thanks"))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::UpstreamRejected);
    assert_eq!(
        error.write_outcome.map(PrWriteOutcome::as_str),
        Some("applied")
    );
    assert_eq!(count(&server, wiremock::http::Method::POST).await, 1);
}

#[tokio::test]
async fn malformed_identity_is_unavailable() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pull_request(&server, "active").await;
    mount_thread_once(&server, discussion_thread()).await;
    mount_connection_data(&server, authenticated("not-a-guid")).await;

    let error = operations(&server, "7.1")
        .update_pull_request_comment(update_params(8, "Updated"))
        .await
        .unwrap_err();
    assert_eq!(error.reason, PrReason::IdentityUnavailable);
    assert_eq!(count(&server, wiremock::http::Method::PATCH).await, 0);
}
