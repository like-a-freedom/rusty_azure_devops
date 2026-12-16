//! T13 WorkItem artifact link tests against a loopback REST backend.

use rusty_azure_devops::domain::pull_request::{
    LinkPullRequestWorkItemParams, ListPullRequestWorkItemsParams, PrReason, PrWriteOutcome,
    UnlinkPullRequestWorkItemParams,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::*;

async fn mount_pr(server: &MockServer, api: &str, artifact_id: Option<String>) {
    let mut body = json!({
        "pullRequestId": 42,
        "status": "active",
        "title": "Demo",
        "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
    });
    if let Some(artifact_id) = artifact_id {
        body["artifactId"] = json!(artifact_id);
    }
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", api))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn mount_wit_get(server: &MockServer, api: &str, id: i32, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/wit/workitems/{id}")))
        .and(query_param("$expand", "relations"))
        .and(query_param("api-version", api))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn mount_pr_work_items(server: &MockServer, api: &str, items: Value) {
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/workitems"
        )))
        .and(query_param("api-version", api))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": items })))
        .mount(server)
        .await;
}

#[tokio::test]
async fn relation_race() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    let artifact_id = format!("vstfs:///Git/PullRequestId/{PROJECT}%2F{REPO_A}%2F42");
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullrequests/42"
        )))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pullRequestId": 42,
            "status": "active",
            "title": "Demo",
            "artifactId": artifact_id,
            "repository": {"id": REPO_A, "name": "web", "project": {"id": PROJECT, "name": "Delivery"}}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/{PROJECT}/_apis/wit/workitems/77")))
        .and(query_param("$expand", "relations"))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 77,
            "rev": 12,
            "fields": { "System.TeamProject": "Delivery" },
            "relations": [
                { "rel": "System.LinkTypes.Related", "url": "https://example.invalid/wit/workItems/1" },
                { "rel": "System.LinkTypes.Related", "url": "https://example.invalid/wit/workItems/2" },
                { "rel": "ArtifactLink", "url": "vstfs:///Git/Commit/abc", "attributes": {"name": "Fixed in Commit"} },
                {
                    "rel": "ArtifactLink",
                    "url": format!("vstfs:///Git/PullRequestId/{PROJECT}%2f{REPO_A}%2f42"),
                    "attributes": {"name": "Pull Request"}
                }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!("/{PROJECT}/_apis/wit/workitems/77")))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(412).set_body_json(json!({
            "message": "TF26071: revision 12 is stale"
        })))
        .mount(&server)
        .await;

    let ops = operations(&server, "7.1");
    let err = ops
        .unlink_pull_request_work_item(UnlinkPullRequestWorkItemParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            work_item_id: 77,
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::RevisionConflict);
    assert_eq!(err.write_outcome, Some(PrWriteOutcome::NotApplied));

    let requests = server.received_requests().await.unwrap_or_default();
    let patches: Vec<_> = requests.iter().filter(|r| r.method == "PATCH").collect();
    let patch_count = patches.len();
    assert_eq!(patch_count, 1);
    let patch: Value = serde_json::from_slice(&patches[0].body).unwrap();
    assert_eq!(patch[0], json!({"op": "test", "path": "/rev", "value": 12}));
    assert_eq!(patch[1]["path"], "/relations/3");
}

#[tokio::test]
async fn list_and_link_lifecycle_and_idempotence() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    let artifact_id = format!("vstfs:///Git/PullRequestId/{PROJECT}%2F{REPO_A}%2F42");
    mount_pr(&server, "7.1", Some(artifact_id.clone())).await;
    mount_wit_get(
        &server,
        "7.1",
        77,
        json!({
            "id": 77,
            "rev": 5,
            "fields": { "System.TeamProject": "Delivery" },
            "relations": [
                { "rel": "System.LinkTypes.Related", "url": "https://example.invalid/wit/workItems/1" }
            ]
        }),
    )
    .await;
    Mock::given(method("PATCH"))
        .and(path(format!("/{PROJECT}/_apis/wit/workitems/77")))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 77,
            "rev": 6,
            "relations": []
        })))
        .mount(&server)
        .await;
    mount_pr_work_items(
        &server,
        "7.1",
        json!([
            { "id": "77", "url": "https://example.invalid/wit/workItems/77" },
            { "id": "88", "url": "https://example.invalid/wit/workItems/88" }
        ]),
    )
    .await;

    let ops = operations(&server, "7.1");
    let page1 = ops
        .list_pull_request_work_items(ListPullRequestWorkItemsParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            limit: Some(1),
            cursor: None,
        })
        .await
        .unwrap();
    assert_eq!(page1.items.len(), 1);
    assert_eq!(page1.items[0].id, 77);
    assert!(page1.next_cursor.is_some());

    let page2 = ops
        .list_pull_request_work_items(ListPullRequestWorkItemsParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            limit: Some(1),
            cursor: page1.next_cursor,
        })
        .await
        .unwrap();
    assert_eq!(page2.items.len(), 1);
    assert_eq!(page2.items[0].id, 88);
    assert_eq!(page2.next_cursor, None);

    let linked = ops
        .link_pull_request_work_item(LinkPullRequestWorkItemParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            work_item_id: 77,
        })
        .await
        .unwrap();
    assert_eq!(linked.write_outcome, PrWriteOutcome::Applied);
    assert_eq!(linked.data.work_item_id, 77);
    assert_eq!(linked.data.rev, 6);
    assert!(linked.data.explicit_relation_present);
    assert_eq!(linked.data.git_associated, Some(true));

    let requests = server.received_requests().await.unwrap_or_default();
    let patches: Vec<_> = requests.iter().filter(|r| r.method == "PATCH").collect();
    assert_eq!(patches.len(), 1);
    assert_eq!(
        patches[0]
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/json-patch+json")
    );
    let patch: Value = serde_json::from_slice(&patches[0].body).unwrap();
    assert_eq!(patch[0], json!({"op": "test", "path": "/rev", "value": 5}));
    assert_eq!(patch[1]["op"], "add");
    assert_eq!(patch[1]["path"], "/relations/-");
    assert_eq!(patch[1]["value"]["rel"], "ArtifactLink");
    assert_eq!(patch[1]["value"]["url"], artifact_id);
    assert_eq!(patch[1]["value"]["attributes"]["name"], "Pull Request");
}

#[tokio::test]
async fn duplicate_link_with_encoded_or_plain_separator_is_unchanged() {
    for existing_url in [
        format!("vstfs:///Git/PullRequestId/{PROJECT}%2f{REPO_A}%2f42"),
        format!("vstfs:///Git/PullRequestId/{PROJECT}/{REPO_A}/42"),
    ] {
        let server = MockServer::start().await;
        mount_project(&server, "6.0", "Delivery").await;
        mount_repositories(&server, "6.0", repositories_page(vec![repo(REPO_A, "web")])).await;
        mount_pr(&server, "6.0", None).await;
        mount_wit_get(
            &server,
            "6.0",
            77,
            json!({
                "id": 77,
                "rev": 9,
                "fields": { "System.TeamProject": "Delivery" },
                "relations": [{
                    "rel": "ArtifactLink",
                    "url": existing_url,
                    "attributes": {"name": "Pull Request"}
                }]
            }),
        )
        .await;
        mount_pr_work_items(&server, "6.0", json!([])).await;

        let ops = operations(&server, "6.0");
        let res = ops
            .link_pull_request_work_item(LinkPullRequestWorkItemParams {
                project: "Delivery".to_string(),
                repository: "web".to_string(),
                pull_request_id: 42,
                work_item_id: 77,
            })
            .await
            .unwrap();
        assert_eq!(res.write_outcome, PrWriteOutcome::NotApplied);
        assert_eq!(res.data.rev, 9);
        assert!(res.data.explicit_relation_present);
        assert_eq!(res.data.git_associated, Some(false));

        let requests = server.received_requests().await.unwrap_or_default();
        assert_eq!(requests.iter().filter(|r| r.method == "PATCH").count(), 0);
    }
}

#[tokio::test]
async fn unlink_removes_only_matching_relation_and_reports_retained_git_association() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pr(
        &server,
        "7.1",
        Some(format!(
            "vstfs:///Git/PullRequestId/{PROJECT}%2F{REPO_A}%2F42"
        )),
    )
    .await;
    mount_wit_get(
        &server,
        "7.1",
        77,
        json!({
            "id": 77,
            "rev": 3,
            "fields": { "System.TeamProject": "Delivery" },
            "relations": [
                { "rel": "System.LinkTypes.Related", "url": "https://example.invalid/wit/workItems/1" },
                {
                    "rel": "ArtifactLink",
                    "url": format!("vstfs:///Git/PullRequestId/{PROJECT}%2F{REPO_A}%2F42"),
                    "attributes": {"name": "Pull Request"}
                }
            ]
        }),
    )
    .await;
    Mock::given(method("PATCH"))
        .and(path(format!("/{PROJECT}/_apis/wit/workitems/77")))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 77,
            "rev": 4,
            "relations": [
                { "rel": "System.LinkTypes.Related", "url": "https://example.invalid/wit/workItems/1" }
            ]
        })))
        .mount(&server)
        .await;
    // Commit-derived association still keeps WorkItem #77 in Git workitems.
    mount_pr_work_items(
        &server,
        "7.1",
        json!([{ "id": "77", "url": "https://example.invalid/wit/workItems/77" }]),
    )
    .await;

    let ops = operations(&server, "7.1");
    let res = ops
        .unlink_pull_request_work_item(UnlinkPullRequestWorkItemParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            work_item_id: 77,
            confirm: Some(true),
        })
        .await
        .unwrap();
    assert_eq!(res.write_outcome, PrWriteOutcome::Applied);
    assert_eq!(res.data.rev, 4);
    assert!(!res.data.explicit_relation_present);
    assert_eq!(res.data.git_associated, Some(true));

    let requests = server.received_requests().await.unwrap_or_default();
    let patches: Vec<_> = requests.iter().filter(|r| r.method == "PATCH").collect();
    assert_eq!(patches.len(), 1);
    let patch: Value = serde_json::from_slice(&patches[0].body).unwrap();
    assert_eq!(patch[1], json!({"op": "remove", "path": "/relations/1"}));
}

#[tokio::test]
async fn unlink_absent_relation_is_unchanged_and_requires_confirmation() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pr(&server, "7.1", None).await;
    mount_wit_get(
        &server,
        "7.1",
        77,
        json!({
            "id": 77,
            "rev": 2,
            "fields": { "System.TeamProject": "Delivery" },
            "relations": [
                { "rel": "System.LinkTypes.Related", "url": "https://example.invalid/wit/workItems/1" }
            ]
        }),
    )
    .await;
    mount_pr_work_items(&server, "7.1", json!([])).await;

    let ops = operations(&server, "7.1");
    let unconfirmed = ops
        .unlink_pull_request_work_item(UnlinkPullRequestWorkItemParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            work_item_id: 77,
            confirm: None,
        })
        .await
        .unwrap_err();
    assert_eq!(unconfirmed.reason, PrReason::ConfirmationRequired);
    assert_eq!(unconfirmed.write_outcome, Some(PrWriteOutcome::NotApplied));

    let unchanged = ops
        .unlink_pull_request_work_item(UnlinkPullRequestWorkItemParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            work_item_id: 77,
            confirm: Some(true),
        })
        .await
        .unwrap();
    assert_eq!(unchanged.write_outcome, PrWriteOutcome::NotApplied);
    assert_eq!(unchanged.data.rev, 2);
    assert!(!unchanged.data.explicit_relation_present);
    assert_eq!(unchanged.data.git_associated, Some(false));

    let requests = server.received_requests().await.unwrap_or_default();
    assert_eq!(requests.iter().filter(|r| r.method == "PATCH").count(), 0);
}

#[tokio::test]
async fn scope_ambiguous_and_unknown_outcome_refusals() {
    // Cross-project WorkItem is refused before any PATCH.
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_pr(&server, "7.1", None).await;
    mount_wit_get(
        &server,
        "7.1",
        77,
        json!({
            "id": 77,
            "rev": 5,
            "fields": { "System.TeamProject": "OtherProject" },
            "relations": []
        }),
    )
    .await;
    mount_wit_get(
        &server,
        "7.1",
        78,
        json!({
            "id": 78,
            "rev": 5,
            "relations": []
        }),
    )
    .await;
    let ops = operations(&server, "7.1");
    let cross_project = ops
        .link_pull_request_work_item(LinkPullRequestWorkItemParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            work_item_id: 77,
        })
        .await
        .unwrap_err();
    assert_eq!(cross_project.reason, PrReason::ScopeUnverified);
    assert_eq!(
        cross_project.write_outcome,
        Some(PrWriteOutcome::NotApplied)
    );

    let missing_project = ops
        .link_pull_request_work_item(LinkPullRequestWorkItemParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            work_item_id: 78,
        })
        .await
        .unwrap_err();
    assert_eq!(missing_project.reason, PrReason::ScopeUnverified);

    // Ambiguous duplicate relations are refused before PATCH.
    let amb_server = MockServer::start().await;
    mount_project(&amb_server, "7.1", "Delivery").await;
    mount_repositories(
        &amb_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    mount_pr(&amb_server, "7.1", None).await;
    let rel_url = format!("vstfs:///Git/PullRequestId/{PROJECT}%2F{REPO_A}%2F42");
    mount_wit_get(
        &amb_server,
        "7.1",
        79,
        json!({
            "id": 79,
            "rev": 5,
            "fields": { "System.TeamProject": "Delivery" },
            "relations": [
                { "rel": "ArtifactLink", "url": rel_url, "attributes": {"name": "Pull Request"} },
                { "rel": "ArtifactLink", "url": rel_url, "attributes": {"name": "Pull Request"} }
            ]
        }),
    )
    .await;
    let amb_ops = operations(&amb_server, "7.1");
    let amb_err = amb_ops
        .unlink_pull_request_work_item(UnlinkPullRequestWorkItemParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            work_item_id: 79,
            confirm: Some(true),
        })
        .await
        .unwrap_err();
    assert_eq!(amb_err.reason, PrReason::AmbiguousRelation);
    assert_eq!(amb_err.write_outcome, Some(PrWriteOutcome::NotApplied));
    assert_eq!(
        amb_server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter(|r| r.method == "PATCH")
            .count(),
        0
    );

    // 500 on PATCH yields write_outcome_unknown and is dispatched once.
    let fail_server = MockServer::start().await;
    mount_project(&fail_server, "7.1", "Delivery").await;
    mount_repositories(
        &fail_server,
        "7.1",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    mount_pr(&fail_server, "7.1", None).await;
    mount_wit_get(
        &fail_server,
        "7.1",
        80,
        json!({
            "id": 80,
            "rev": 5,
            "fields": { "System.TeamProject": "Delivery" },
            "relations": []
        }),
    )
    .await;
    Mock::given(method("PATCH"))
        .and(path(format!("/{PROJECT}/_apis/wit/workitems/80")))
        .respond_with(ResponseTemplate::new(500))
        .mount(&fail_server)
        .await;
    let fail_ops = operations(&fail_server, "7.1");
    let unknown = fail_ops
        .link_pull_request_work_item(LinkPullRequestWorkItemParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            work_item_id: 80,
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
            .filter(|r| r.method == "PATCH")
            .count(),
        1
    );
}
