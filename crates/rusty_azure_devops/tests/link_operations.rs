use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use azure_devops_client::{AzureError, AzureSdkClient, HttpError};
use rusty_azure_devops::{
    domain::{ManageWorkItemLinkParams, WorkItemId},
    operations::LinkOperations,
};
use serde_json::json;
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::method};

fn params(action: &str) -> ManageWorkItemLinkParams {
    ManageWorkItemLinkParams {
        action: action.into(),
        source_id: WorkItemId::Int(100),
        target: WorkItemId::Int(101),
        link_type: None,
        attributes: None,
    }
}

fn service(server: &MockServer) -> LinkOperations {
    let endpoint = format!("{}/tfs/DefaultCollection", server.uri());
    LinkOperations::new(Arc::new(
        AzureSdkClient::builder(endpoint, "fake-pat", "")
            .build()
            .unwrap(),
    ))
}

#[tokio::test]
async fn concurrent_removal_conflicts_without_deleting_successor() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(json!({
        "id":100, "rev":7, "fields":{}, "url":"https://example.com/_apis/wit/workItems/100", "relations":[
            {"rel":"System.LinkTypes.Related", "url":"https://example.com/_apis/wit/workItems/101", "attributes":{}},
            {"rel":"System.LinkTypes.Related", "url":"https://example.com/_apis/wit/workItems/102", "attributes":{}}
        ]
    }))).mount(&server).await;
    let successor_removed = Arc::new(AtomicBool::new(false));
    let removed = successor_removed.clone();
    Mock::given(method("PATCH"))
        .respond_with(move |req: &Request| {
            let patch: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
            // Another writer removed index 0 and advanced rev to 8 after our read.
            if patch[0] == json!({"op":"test", "path":"/rev", "value":7}) {
                ResponseTemplate::new(412)
            } else {
                removed.store(true, Ordering::SeqCst);
                ResponseTemplate::new(200).set_body_json(json!({"id":100,"rev":9,"fields":{}}))
            }
        })
        .mount(&server)
        .await;
    let result = service(&server)
        .manage_work_item_link(params("remove"))
        .await;
    assert!(
        matches!(result, Err(AzureError::Http(HttpError::Conflict))),
        "stale removal must return a typed conflict: {result:?}"
    );
    assert!(
        !successor_removed.load(Ordering::SeqCst),
        "successor was removed"
    );
    let requests = server.received_requests().await.unwrap();
    assert!(
        requests.iter().any(|r| r.method.as_str() == "PATCH"),
        "result: {result:?}"
    );
}

#[tokio::test]
async fn remove_without_revision_does_not_send_patch() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(json!({
        "id":100, "fields":{}, "url":"https://example.com/_apis/wit/workItems/100", "relations":[
            {"rel":"System.LinkTypes.Related", "url":"https://example.com/_apis/wit/workItems/101", "attributes":{}}
        ]
    }))).mount(&server).await;
    let result = service(&server)
        .manage_work_item_link(params("remove"))
        .await;
    assert!(result.unwrap_err().to_string().contains("revision"));
    assert!(
        !server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .any(|r| r.method.as_str() == "PATCH")
    );
}

#[tokio::test]
async fn add_returns_relations_from_readback_when_patch_omits_them() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":100, "rev":8, "fields":{}, "url":"https://example.com/_apis/wit/workItems/100"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(json!({
        "id":100, "rev":8, "fields":{}, "url":"https://example.com/_apis/wit/workItems/100", "relations":[
            {"rel":"System.LinkTypes.Related", "url":"https://example.com/_apis/wit/workItems/101", "attributes":{}}
        ]
    }))).expect(1).mount(&server).await;
    let result = service(&server)
        .manage_work_item_link(params("add"))
        .await
        .unwrap();
    assert!(result.success);
    assert_eq!(
        result.relations.unwrap()[0].url,
        "https://example.com/_apis/wit/workItems/101"
    );
}

#[tokio::test]
async fn remove_returns_remaining_relations_from_readback() {
    use std::sync::atomic::AtomicUsize;
    let server = MockServer::start().await;
    let reads = Arc::new(AtomicUsize::new(0));
    let read_count = reads.clone();
    Mock::given(method("GET")).respond_with(move |_: &Request| {
        let first = read_count.fetch_add(1, Ordering::SeqCst) == 0;
        let relations = if first { json!([
            {"rel":"System.LinkTypes.Related", "url":"https://example.com/_apis/wit/workItems/101", "attributes":{}},
            {"rel":"System.LinkTypes.Related", "url":"https://example.com/_apis/wit/workItems/102", "attributes":{}}
        ]) } else { json!([
            {"rel":"System.LinkTypes.Related", "url":"https://example.com/_apis/wit/workItems/102", "attributes":{}}
        ]) };
        ResponseTemplate::new(200).set_body_json(json!({"id":100, "rev":if first {7} else {8}, "fields":{}, "url":"https://example.com/_apis/wit/workItems/100", "relations":relations}))
    }).mount(&server).await;
    Mock::given(method("PATCH"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id":100,"rev":8,"fields":{},"url":"https://example.com/_apis/wit/workItems/100"}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let result = service(&server)
        .manage_work_item_link(params("remove"))
        .await
        .unwrap();
    assert!(result.success);
    let relations = result.relations.unwrap();
    assert_eq!(relations.len(), 1);
    assert_eq!(
        relations[0].url,
        "https://example.com/_apis/wit/workItems/102"
    );
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn failed_readback_reports_applied_write_without_retrying_it() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":100, "rev":8, "fields":{}, "url":"https://example.com/_apis/wit/workItems/100"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let result = service(&server)
        .manage_work_item_link(params("add"))
        .await
        .unwrap();
    assert!(result.success);
    assert!(result.relations.is_none());
    assert!(result.message.unwrap().contains("applied"));
}

#[tokio::test]
async fn add_uses_relations_confirmed_by_patch_without_another_read() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":100, "rev":8, "fields":{}, "url":"https://example.com/_apis/wit/workItems/100",
            "relations":[{"rel":"System.LinkTypes.Related","url":"https://example.com/_apis/wit/workItems/101","attributes":{}}]
        })))
        .expect(1)
        .mount(&server).await;
    let result = service(&server)
        .manage_work_item_link(params("add"))
        .await
        .unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    assert_eq!(
        result.relations.unwrap()[0].url,
        "https://example.com/_apis/wit/workItems/101"
    );
}

#[tokio::test]
async fn removal_requires_a_valid_revision_from_the_requested_work_item() {
    for (id, rev) in [(200, 7), (100, -1), (100, 0)] {
        let server = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":id, "rev":rev, "fields":{}, "url":format!("https://example.com/_apis/wit/workItems/{id}"),
            "relations":[{"rel":"System.LinkTypes.Related","url":"https://example.com/_apis/wit/workItems/101","attributes":{}}]
        }))).mount(&server).await;
        let result = service(&server)
            .manage_work_item_link(params("remove"))
            .await;
        let requests = server.received_requests().await.unwrap();
        assert!(
            requests.iter().all(|r| r.method == "GET"),
            "dispatched using id={id}, rev={rev}"
        );
        assert!(matches!(
            result,
            Err(AzureError::Http(HttpError::Decode(_)))
        ));
    }
}

#[tokio::test]
async fn human_cli_reports_applied_write_when_readback_fails() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":100, "rev":8, "fields":{}, "url":"https://example.com/_apis/wit/workItems/100"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_ado-cli"))
        .env_clear()
        .env(
            "ADO_BASE_URL",
            format!("{}/tfs/DefaultCollection", server.uri()),
        )
        .env("ADO_TOKEN", "synthetic-pat")
        .env("ADO_DEFAULT_PROJECT", "Delivery")
        .args(["manage-link", "add", "100", "101"])
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let message = String::from_utf8(output.stdout).unwrap();
    assert!(
        message.contains("applied") && message.contains("could not be retrieved"),
        "{message}"
    );
}

#[tokio::test]
async fn hyperlink_round_trip_preserves_url_and_only_removes_exact_match() {
    use rusty_azure_devops::operations::WorkItemOperations;
    let server = MockServer::start().await;
    let first = "https://example.test/guide/101";
    let second = "https://wiki.example.test/_apis/wit/workItems/101";
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(json!({
        "id":100,"rev":7,"fields":{},"url":"https://example.test/100",
        "relations":[{"rel":"Hyperlink","url":first,"attributes":{}},{"rel":"Hyperlink","url":second,"attributes":{}}]
    }))).mount(&server).await;
    Mock::given(method("PATCH"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":100,"rev":8,"fields":{},"url":"https://example.test/100",
            "relations":[{"rel":"Hyperlink","url":first,"attributes":{}}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let client = AzureSdkClient::builder(server.uri(), "fake", "org")
        .build()
        .unwrap();
    let result = WorkItemOperations::new(Arc::new(client))
        .get_work_item(serde_json::from_value(json!({"id":100,"$expand":"relations"})).unwrap())
        .await
        .unwrap();
    let links = result.relations.unwrap();
    assert_eq!(links[0].url, first);
    assert_eq!(links[1].url, second);
    let mut args = params("remove");
    args.link_type = Some("Hyperlink".into());
    args.target = WorkItemId::Str("101".into());
    assert!(
        service(&server)
            .manage_work_item_link(args.clone())
            .await
            .is_err()
    );
    args.target = WorkItemId::Str(links[1].url.clone());
    service(&server).manage_work_item_link(args).await.unwrap();
    let requests = server.received_requests().await.unwrap();
    let patch: serde_json::Value = serde_json::from_slice(&requests.last().unwrap().body).unwrap();
    assert_eq!(patch[1]["path"], "/relations/1");
}

#[tokio::test]
async fn duplicate_target_or_non_rest_suffix_never_triggers_patch() {
    for paths in [
        vec!["/guide/101"],
        vec!["/a/_apis/wit/workItems/101", "/b/_apis/wit/workItems/101"],
    ] {
        let server = MockServer::start().await;
        let relations=paths.iter().map(|path|json!({"rel":"System.LinkTypes.Related","url":format!("https://example.test{path}"),"attributes":{}})).collect::<Vec<_>>();
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":100,"rev":7,"fields":{},"url":"https://example.test/100","relations":relations
            })))
            .mount(&server)
            .await;
        Mock::given(method("PATCH"))
            .respond_with(ResponseTemplate::new(409))
            .expect(0)
            .mount(&server)
            .await;
        assert!(
            service(&server)
                .manage_work_item_link(params("remove"))
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn stale_readback_cannot_confirm_the_new_relations() {
    let server = MockServer::start().await;
    for (verb, rev) in [("PATCH", 8), ("GET", 7)] {
        Mock::given(method(verb))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":100,"rev":rev,"fields":{},"url":"https://example.test/100"
            })))
            .expect(1)
            .mount(&server)
            .await;
    }
    let result = service(&server)
        .manage_work_item_link(params("add"))
        .await
        .unwrap();
    assert!(result.success && result.relations.is_none() && result.message.is_some());
}
