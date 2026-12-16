//! T11 bounded unified diffs against a loopback REST backend.

use rusty_azure_devops::domain::pull_request::{GetPullRequestDiffParams, PrReason};
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::*;

const BASE: &str = "1111111111111111111111111111111111111111";
const ITER1_SRC: &str = "3333333333333333333333333333333333333333";
const TARGET: &str = "2222222222222222222222222222222222222222";

fn iterations_route() -> String {
    format!("/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations")
}

fn changes_route() -> String {
    format!("/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations/2/changes")
}

fn items_route() -> String {
    format!("/{PROJECT}/_apis/git/repositories/{REPO_A}/items")
}

async fn mount_iteration_and_changes(server: &MockServer, entries: Vec<Value>) {
    Mock::given(method("GET"))
        .and(path(iterations_route()))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 2,
            "value": [
                {
                    "id": 1,
                    "sourceRefCommit": {"commitId": BASE},
                    "targetRefCommit": {"commitId": BASE},
                    "commonRefCommit": {"commitId": BASE}
                },
                {
                    "id": 2,
                    "sourceRefCommit": {"commitId": TARGET},
                    "targetRefCommit": {"commitId": BASE},
                    "commonRefCommit": {"commitId": BASE}
                }
            ]
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(changes_route()))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": entries,
            "nextSkip": 0,
            "nextTop": 0
        })))
        .mount(server)
        .await;
}

#[tokio::test]
async fn bounded_diff() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_iteration_and_changes(
        &server,
        vec![
            json!({
                "changeTrackingId": 3,
                "changeType": "edit",
                "item": {"path": "/src/no_nl.txt", "objectId": TARGET}
            }),
            json!({
                "changeTrackingId": 4,
                "changeType": "edit",
                "item": {"path": "/src/huge.txt", "objectId": TARGET}
            }),
        ],
    )
    .await;

    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/src/no_nl.txt"))
        .and(query_param("versionDescriptor.version", BASE))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"line1\nold"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/src/no_nl.txt"))
        .and(query_param("versionDescriptor.version", TARGET))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"line1\nnew\n"))
        .mount(&server)
        .await;

    let oversized = vec![b'a'; 512 * 1024 + 1];
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/src/huge.txt"))
        .and(query_param("versionDescriptor.version", BASE))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"small\n".to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/src/huge.txt"))
        .and(query_param("versionDescriptor.version", TARGET))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(oversized))
        .mount(&server)
        .await;

    let ops = operations(&server, "7.1");
    let diff = ops
        .get_pull_request_diff(GetPullRequestDiffParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            iteration: 2,
            compare_to: None,
            change_tracking_id: 3,
        })
        .await
        .expect("diff without trailing newline");
    let patch = diff.unified_diff.expect("unified diff");
    assert!(patch.contains("\\ No newline at end of file"), "{patch}");

    let large = ops
        .get_pull_request_diff(GetPullRequestDiffParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            iteration: 2,
            compare_to: None,
            change_tracking_id: 4,
        })
        .await
        .expect("oversized diff returns omission reason");
    assert_eq!(large.omission_reason.as_deref(), Some("size_limit"));
    assert!(large.unified_diff.is_none());
}

#[tokio::test]
async fn compare_to_rename_add_and_delete() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(iterations_route()))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 2,
            "value": [
                {
                    "id": 1,
                    "sourceRefCommit": {"commitId": ITER1_SRC},
                    "targetRefCommit": {"commitId": BASE},
                    "commonRefCommit": {"commitId": BASE}
                },
                {
                    "id": 2,
                    "sourceRefCommit": {"commitId": TARGET},
                    "targetRefCommit": {"commitId": BASE},
                    "commonRefCommit": {"commitId": BASE}
                }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations/2/changes"
        )))
        .and(query_param("$compareTo", "1"))
        .and(query_param("api-version", "7.1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [
                {
                    "changeTrackingId": 10,
                    "changeType": "rename",
                    "sourceServerItem": "/src/old_name.rs",
                    "item": {"path": "/src/new_name.rs", "objectId": TARGET}
                },
                {
                    "changeTrackingId": 11,
                    "changeType": "add",
                    "item": {"path": "/src/added.rs", "objectId": TARGET}
                },
                {
                    "changeTrackingId": 12,
                    "changeType": "delete",
                    "item": {"path": "/src/deleted.rs", "objectId": ITER1_SRC}
                }
            ],
            "nextSkip": 0,
            "nextTop": 0
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/src/old_name.rs"))
        .and(query_param("versionDescriptor.version", ITER1_SRC))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"pub fn x() {}\n"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/src/new_name.rs"))
        .and(query_param("versionDescriptor.version", TARGET))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"pub fn x() {}\n"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/src/added.rs"))
        .and(query_param("versionDescriptor.version", TARGET))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"new file\n"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/src/deleted.rs"))
        .and(query_param("versionDescriptor.version", ITER1_SRC))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"old file\n"))
        .mount(&server)
        .await;

    let ops = operations(&server, "7.1");
    let renamed = ops
        .get_pull_request_diff(GetPullRequestDiffParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            iteration: 2,
            compare_to: Some(1),
            change_tracking_id: 10,
        })
        .await
        .expect("rename-only diff");
    assert_eq!(renamed.old_commit_id, ITER1_SRC);
    assert_eq!(renamed.new_commit_id, TARGET);
    assert_eq!(
        renamed.unified_diff.as_deref(),
        Some("rename from src/old_name.rs\nrename to src/new_name.rs\n")
    );
    assert_eq!(renamed.omission_reason, None);

    let added = ops
        .get_pull_request_diff(GetPullRequestDiffParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            iteration: 2,
            compare_to: Some(1),
            change_tracking_id: 11,
        })
        .await
        .expect("added diff");
    assert_eq!(added.old_path, None);
    assert_eq!(added.new_path.as_deref(), Some("/src/added.rs"));
    let added_patch = added.unified_diff.expect("added patch");
    assert!(added_patch.contains("--- /dev/null\n+++ b/src/added.rs\n"));
    assert!(added_patch.contains("+new file\n"));

    let deleted = ops
        .get_pull_request_diff(GetPullRequestDiffParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            iteration: 2,
            compare_to: Some(1),
            change_tracking_id: 12,
        })
        .await
        .expect("deleted diff");
    assert_eq!(deleted.old_path.as_deref(), Some("/src/deleted.rs"));
    assert_eq!(deleted.new_path, None);
    let deleted_patch = deleted.unified_diff.expect("deleted patch");
    assert!(deleted_patch.contains("--- a/src/deleted.rs\n+++ /dev/null\n"));
    assert!(deleted_patch.contains("-old file\n"));
}

#[tokio::test]
async fn omission_reasons_and_validation_across_rest() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    mount_repositories(&server, "7.1", repositories_page(vec![repo(REPO_A, "web")])).await;
    mount_iteration_and_changes(
        &server,
        vec![
            json!({
                "changeTrackingId": 20,
                "changeType": "edit",
                "item": {"path": "/assets/logo.png", "objectId": TARGET}
            }),
            json!({
                "changeTrackingId": 21,
                "changeType": "edit",
                "item": {"path": "/docs/latin1.txt", "objectId": TARGET}
            }),
            json!({
                "changeTrackingId": 22,
                "changeType": "add",
                "item": {"path": "/blobs/archive.bin", "objectId": TARGET}
            }),
            json!({
                "changeTrackingId": 23,
                "changeType": "edit",
                "item": {
                    "path": "/vendor/sub",
                    "objectId": TARGET,
                    "gitObjectType": "commit"
                }
            }),
            json!({
                "changeTrackingId": 0,
                "changeType": "add",
                "item": {"path": "/src/dir", "isFolder": true}
            }),
        ],
    )
    .await;

    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/assets/logo.png"))
        .and(query_param("versionDescriptor.version", BASE))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x89PNG\r\n\x1a\n\x00".to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/assets/logo.png"))
        .and(query_param("versionDescriptor.version", TARGET))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"\x89PNG\r\n\x1a\n\x00".to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/docs/latin1.txt"))
        .and(query_param("versionDescriptor.version", BASE))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"ok\n".to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/docs/latin1.txt"))
        .and(query_param("versionDescriptor.version", TARGET))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0xff, 0xfe, b'\n']))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/blobs/archive.bin"))
        .and(query_param("versionDescriptor.version", TARGET))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(
            b"version https://git-lfs.github.com/spec/v1\noid sha256:4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393\nsize 99\n".to_vec(),
        ))
        .mount(&server)
        .await;
    let submodule_fetch = Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("path", "/vendor/sub"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount_as_scoped(&server)
        .await;

    let ops = operations(&server, "7.1");
    for (tracking_id, expected_reason) in [
        (20, "binary"),
        (21, "non_utf8"),
        (22, "lfs"),
        (23, "submodule"),
    ] {
        let diff = ops
            .get_pull_request_diff(GetPullRequestDiffParams {
                project: "Delivery".to_string(),
                repository: "web".to_string(),
                pull_request_id: 42,
                iteration: 2,
                compare_to: None,
                change_tracking_id: tracking_id,
            })
            .await
            .expect("omitted diff");
        assert_eq!(diff.omission_reason.as_deref(), Some(expected_reason));
        assert!(diff.unified_diff.is_none());
    }
    drop(submodule_fetch);

    let missing_tracking = ops
        .get_pull_request_diff(GetPullRequestDiffParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            iteration: 2,
            compare_to: None,
            change_tracking_id: 999,
        })
        .await
        .unwrap_err();
    assert_eq!(missing_tracking.reason, PrReason::NotFound);

    let missing_iter = ops
        .get_pull_request_diff(GetPullRequestDiffParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            iteration: 9,
            compare_to: None,
            change_tracking_id: 20,
        })
        .await
        .unwrap_err();
    assert_eq!(missing_iter.reason, PrReason::NotFound);

    let bad_compare = ops
        .get_pull_request_diff(GetPullRequestDiffParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            iteration: 2,
            compare_to: Some(2),
            change_tracking_id: 20,
        })
        .await
        .unwrap_err();
    assert_eq!(bad_compare.reason, PrReason::InvalidInput);
}

#[tokio::test]
async fn supports_iterations_false_refuses_diff_and_on_prem_works() {
    let server = MockServer::start().await;
    mount_project(&server, "6.0", "Delivery").await;
    mount_repositories(&server, "6.0", repositories_page(vec![repo(REPO_A, "web")])).await;
    Mock::given(method("GET"))
        .and(path(iterations_route()))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"count": 0, "value": []})))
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
            "supportsIterations": false
        })))
        .mount(&server)
        .await;

    let ops = operations(&server, "6.0");
    let err = ops
        .get_pull_request_diff(GetPullRequestDiffParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            iteration: 1,
            compare_to: None,
            change_tracking_id: 1,
        })
        .await
        .unwrap_err();
    assert_eq!(err.reason, PrReason::UnsupportedOperation);

    let on_prem_server = MockServer::start().await;
    mount_project(&on_prem_server, "6.0", "Delivery").await;
    mount_repositories(
        &on_prem_server,
        "6.0",
        repositories_page(vec![repo(REPO_A, "web")]),
    )
    .await;
    Mock::given(method("GET"))
        .and(path(iterations_route()))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1,
            "value": [{
                "id": 1,
                "sourceRefCommit": {"commitId": TARGET},
                "targetRefCommit": {"commitId": BASE},
                "commonRefCommit": {"commitId": BASE}
            }]
        })))
        .mount(&on_prem_server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_A}/pullRequests/42/iterations/1/changes"
        )))
        .and(query_param("api-version", "6.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "changeEntries": [{
                "changeTrackingId": 7,
                "changeType": "edit",
                "item": {"path": "/README.md", "objectId": TARGET}
            }],
            "nextSkip": 0,
            "nextTop": 0
        })))
        .mount(&on_prem_server)
        .await;
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("api-version", "6.0"))
        .and(query_param("path", "/README.md"))
        .and(query_param("versionDescriptor.version", BASE))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"hello\n".to_vec()))
        .mount(&on_prem_server)
        .await;
    Mock::given(method("GET"))
        .and(path(items_route()))
        .and(query_param("api-version", "6.0"))
        .and(query_param("path", "/README.md"))
        .and(query_param("versionDescriptor.version", TARGET))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"hello world\n".to_vec()))
        .mount(&on_prem_server)
        .await;

    let on_prem_ops = operations(&on_prem_server, "6.0");
    let diff = on_prem_ops
        .get_pull_request_diff(GetPullRequestDiffParams {
            project: "Delivery".to_string(),
            repository: "web".to_string(),
            pull_request_id: 42,
            iteration: 1,
            compare_to: None,
            change_tracking_id: 7,
        })
        .await
        .expect("6.0 diff");
    assert!(
        diff.unified_diff
            .as_deref()
            .unwrap()
            .contains("-hello\n+hello world\n")
    );
}
