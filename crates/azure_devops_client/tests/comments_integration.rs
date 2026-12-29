use azure_devops_client::AzureDevOpsClient;
use azure_devops_client::AzureSdkClient;
use serde_json::json;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn create_work_item_and_add_comment_flow() {
    let server = MockServer::start().await;

    // Stub create work item (include required fields expected by SDK)
    let create_resp = json!({ "id": 42, "rev": 1, "url": "http://example.local/org/proj/_workitems/42", "fields": { "System.Title": "test" } });
    Mock::given(method("POST"))
        .and(wiremock::matchers::path_regex(r".*/workitems/\$Task"))
        .respond_with(ResponseTemplate::new(200).set_body_json(create_resp))
        .mount(&server)
        .await;

    // Stub add comment (return fields the SDK will parse)
    let comment_resp = json!({ "id": 1, "text": "hello", "createdBy": { "graphSubjectBase": { "displayName": "Tester" } }, "createdDate": "2020-01-01T00:00:00Z", "url": "http://example.local/org/proj/_apis/wit/workItems/42/comments/1" });
    Mock::given(method("POST"))
        .and(wiremock::matchers::path_regex(
            r"^/org/proj/_apis/wit/workItems/42/comments$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(comment_resp))
        .mount(&server)
        .await;

    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .build()
        .expect("loopback HTTP mock endpoint");
    let patch = serde_json::json!([
        { "op": "add", "path": "/fields/System.Title", "value": "test" }
    ]);
    let wi = client
        .create_work_item("proj", "Task", &patch)
        .await
        .expect("create ok");
    assert_eq!(wi.id, 42);

    let comment = azure_devops_client::Comment {
        id: None,
        author: None,
        text: "hello".into(),
        created_at: None,
    };
    let added = client
        .add_comment_in_project("proj", wi.id, &comment)
        .await
        .expect("comment added");
    assert_eq!(added.text, "hello");
}

#[tokio::test]
async fn add_comment_not_found_does_not_write_history() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .project("proj")
        .build()
        .expect("loopback HTTP mock endpoint");
    let comment = azure_devops_client::Comment {
        id: None,
        author: None,
        text: "hello".into(),
        created_at: None,
    };
    std::assert_matches!(
        client.add_comment(42, &comment).await,
        Err(azure_devops_client::AzureError::Http(
            azure_devops_client::HttpError::NotFound
        ))
    );
}
