use azure_devops_client::{AzureDevOpsClient, AzureSdkClient};
use serde_json::json;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

#[tokio::test]
async fn get_requests_and_returns_relations() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42, "url": "https://example.test/42", "fields": {"System.Title": "title"},
            "relations": [{"rel": "System.LinkTypes.Related", "attributes": {}, "url": "https://example.test/43"}]
        })))
        .mount(&server).await;
    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .build()
        .unwrap();
    let item = client
        .get_work_item(42, None, Some("relations"))
        .await
        .unwrap();
    assert_eq!(item.relations.unwrap()[0].url, "https://example.test/43");
    let requests = server.received_requests().await.unwrap();
    assert!(
        requests[0]
            .url
            .query_pairs()
            .any(|(k, v)| k == "$expand" && v == "relations")
    );
}

#[tokio::test]
async fn batch_requests_relations_and_keeps_only_selected_fields() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(200).set_body_json(json!({
        "count": 1, "value": [{"id": 42, "url": "https://example.test/42",
            "fields": {"System.Title": "title", "System.State": "Active"},
            "relations": [{"rel": "System.LinkTypes.Related", "attributes": {}, "url": "https://example.test/43"}]}]
    }))).mount(&server).await;
    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .build()
        .unwrap();
    let items = client
        .batch_get_work_items(&[42], Some(&["System.Title"]))
        .await
        .unwrap();
    let requests = server.received_requests().await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body["$expand"], "relations");
    assert!(body.get("fields").is_none());
    assert_eq!(
        items[0].relations.as_ref().unwrap()[0].url,
        "https://example.test/43"
    );
    assert_eq!(items[0].fields, json!({"System.Title": "title"}));
}

#[tokio::test]
async fn wiql_merges_tree_results_before_applying_limit() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "queryType": "tree", "workItems": [{"id": 1}, {"id": 1}],
            "workItemRelations": [{"target": {"id": 2}}, {"source": {"id": 2}, "target": {"id": 3}}]
        })))
        .mount(&server)
        .await;
    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .build()
        .unwrap();
    let ids = client
        .query_wiql("proj", "SELECT * FROM WorkItemLinks", 3)
        .await
        .unwrap();
    assert_eq!(ids, vec![1, 2, 3]);
}

#[tokio::test]
async fn expanded_reads_return_empty_relations_and_unexpanded_reads_omit_them() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42, "url": "https://example.test/42", "fields": {}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count": 1, "value": [{"id": 42, "url": "https://example.test/42", "fields": {}}]
        })))
        .mount(&server)
        .await;
    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .build()
        .unwrap();
    assert!(
        client
            .get_work_item(42, None, None)
            .await
            .unwrap()
            .relations
            .is_none()
    );
    assert!(
        client
            .get_work_item(42, None, Some("relations"))
            .await
            .unwrap()
            .relations
            .unwrap()
            .is_empty()
    );
    assert!(
        client.batch_get_work_items(&[42], None).await.unwrap()[0]
            .relations
            .as_ref()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn get_with_fields_and_relations_projects_locally_on_initial_and_fallback() {
    use wiremock::matchers::path_regex;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path_regex(r"/org/proj/_apis/wit/workitems/42$"))
        .respond_with(ResponseTemplate::new(200).set_body_string("invalid json"))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(json!({
        "id": 42, "url": "https://example.test/42", "fields": {"System.Title": "title", "System.State": "Active"},
        "relations": [{"rel": "System.LinkTypes.Related", "attributes": {}, "url": "https://example.test/43"}]
    }))).with_priority(2).mount(&server).await;
    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .project("proj")
        .build()
        .unwrap();
    let item = client
        .get_work_item(42, Some(&["System.Title"]), Some("relations"))
        .await
        .unwrap();
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2, "{:?}", requests);
    for request in &requests {
        assert!(
            request
                .url
                .query_pairs()
                .any(|(k, v)| k == "$expand" && v == "relations")
        );
        assert!(!request.url.query_pairs().any(|(k, _)| k == "fields"));
    }
    assert_eq!(item.fields, json!({"System.Title": "title"}));
    assert_eq!(item.relations.unwrap()[0].url, "https://example.test/43");
}

#[tokio::test]
async fn all_expansion_keeps_project_for_comments_before_projecting_fields() {
    use wiremock::matchers::path_regex;
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path_regex(r"/comments$"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"url": "https://example.test/comments", "comments": []})),
        )
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(json!({
        "id": 42, "url": "https://example.test/42", "fields": {"System.Title": "title", "System.TeamProject": "proj"}
    }))).with_priority(2).mount(&server).await;
    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .build()
        .unwrap();
    let item = client
        .get_work_item(42, Some(&["System.Title"]), Some("All"))
        .await
        .unwrap();
    assert_eq!(item.fields, json!({"System.Title": "title"}));
    assert!(item.relations.unwrap().is_empty());
    let requests = server.received_requests().await.unwrap();
    assert!(
        requests[0]
            .url
            .query_pairs()
            .any(|(k, v)| k == "$expand" && v == "all")
    );
    assert!(!requests[0].url.query_pairs().any(|(k, _)| k == "fields"));
    assert!(requests[1].url.path().contains("/proj/"));
}

#[tokio::test]
async fn wiql_one_hop_deduplicates_before_limiting() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "queryType": "oneHop", "workItemRelations": [
                {"target": {"id": 7}}, {"source": {"id": 7}, "target": {"id": 8}},
                {"source": {"id": 8}, "target": {"id": 9}}]
        })))
        .mount(&server)
        .await;
    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .build()
        .unwrap();
    assert_eq!(
        client
            .query_wiql("proj", "SELECT * FROM WorkItemLinks", 2)
            .await
            .unwrap(),
        vec![7, 8]
    );
}

#[tokio::test]
async fn on_prem_expanded_get_preserves_existing_field_precedence() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 42, "url": "https://example.test/42", "fields": {"System.Title": "title", "System.State": "Active"}
        })))
        .mount(&server).await;
    let client = AzureSdkClient::builder(
        format!("{}/tfs/DefaultCollection/", server.uri()),
        "token",
        "org",
    )
    .build()
    .unwrap();
    let item = client
        .get_work_item(42, Some(&["System.Title"]), Some("relations"))
        .await
        .unwrap();
    let requests = server.received_requests().await.unwrap();
    assert!(
        requests[0]
            .url
            .query_pairs()
            .any(|(k, v)| k == "$expand" && v == "relations")
    );
    assert!(!requests[0].url.query_pairs().any(|(k, _)| k == "fields"));
    assert_eq!(item.fields["System.State"], "Active");
    assert!(item.relations.unwrap().is_empty());
}
