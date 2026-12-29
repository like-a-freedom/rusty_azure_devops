//! Exercise the real SDK against synthetic Azure DevOps responses.
use azure_devops_client::{AzureDevOpsClient, AzureSdkClient};
use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

#[tokio::test]
async fn list_projects_then_create_work_item_in_returned_project() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/org/_apis/projects"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count":1, "value":[{"id":"1","name":"Demo","visibility":"private"}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/org/Demo/_apis/wit/workitems/$Task"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id":123,"url":"https://example.test/1/_workitems/123",
            "fields":{"System.Title":"created"}
        })))
        .expect(1)
        .mount(&server)
        .await;
    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .build()
        .unwrap();
    let projects = client.list_projects().await.unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].name, "Demo");
    let item = client
        .create_work_item(
            &projects[0].name,
            "Task",
            &json!([
                {"op":"add","path":"/fields/System.Title","value":"created"}
            ]),
        )
        .await
        .unwrap();
    assert_eq!(item.id, 123);
    assert_eq!(item.fields["System.Title"], "created");
}

#[tokio::test]
async fn organization_in_endpoint_is_not_appended_twice() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "count":0, "value":[]
        })))
        .mount(&server)
        .await;
    for org in ["org", ""] {
        let client = AzureSdkClient::builder(format!("{}/org/", server.uri()), "token", org)
            .build()
            .unwrap();
        client.list_projects().await.unwrap();
    }
    for request in server.received_requests().await.unwrap() {
        assert_eq!(request.url.path(), "/org/_apis/projects");
    }
}

fn client(server: &MockServer, suffix: &str) -> AzureSdkClient {
    AzureSdkClient::builder(format!("{}{suffix}", server.uri()), "token", "org")
        .project("Delivery")
        .retry(std::sync::Arc::new(azure_devops_client::NoOpRetry))
        .build()
        .unwrap()
}

#[tokio::test]
async fn invalid_write_identity_is_ambiguous_and_never_replayed() {
    use azure_devops_client::{AzureError, HttpError};
    for (verb, id) in [("POST", 0), ("PATCH", 87)] {
        let server = MockServer::start().await;
        Mock::given(method(verb))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id":id,"rev":7,"fields":{},"url":"https://example.test/42"
            })))
            .expect(1)
            .mount(&server)
            .await;
        let client = client(&server, "");
        let patch = json!([{"op":"add","path":"/fields/System.Title","value":"Test"}]);
        let result = if verb == "POST" {
            client.create_work_item("Delivery", "Task", &patch).await
        } else {
            client.update_work_item(42, &patch, None).await
        };
        assert!(
            matches!(
                result,
                Err(AzureError::Http(HttpError::WriteOutcomeUnknown))
            ),
            "{result:?}"
        );
    }
}

#[tokio::test]
async fn batch_reads_reject_missing_duplicate_or_unrequested_work_items() {
    for ids in [vec![87, 42], vec![42, 42], vec![42]] {
        let server = MockServer::start().await;
        let value = ids
            .into_iter()
            .map(|id| json!({"id":id,"url":"https://example.test/42","fields":{}}))
            .collect::<Vec<_>>();
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"count":value.len(),"value":value})),
            )
            .expect(1)
            .mount(&server)
            .await;
        assert!(
            client(&server, "")
                .batch_get_work_items(&[42, 43], None)
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn comments_follow_opaque_tokens_on_both_profiles() {
    for suffix in ["", "/tfs/DefaultCollection"] {
        let server = MockServer::start().await;
        Mock::given(method("GET")).respond_with(|req:&wiremock::Request|{
            let token=req.url.query_pairs().find(|(k,_)|k=="continuationToken");
            let page=match token {
                None=>json!({"count":1,"totalCount":2,"continuationToken":"a&b+%","comments":[{"id":1,"text":"first"}]}),
                Some((_,value)) if value=="a&b+%"=>json!({"count":1,"totalCount":2,"comments":[{"id":2,"text":"second"}]}),
                _=>return ResponseTemplate::new(400)
            };
            ResponseTemplate::new(200).set_body_json(page)
        }).expect(2).mount(&server).await;
        let comments = client(&server, suffix).get_comments(42).await.unwrap();
        assert_eq!(
            comments.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            ["first", "second"]
        );
    }
}

#[tokio::test]
async fn incomplete_or_looping_discussions_fail_closed() {
    for suffix in ["/tfs/DefaultCollection", ""] {
        for page in [
            json!({"count":0}),
            json!({"totalCount":2,"comments":[]}),
            json!({"count":2,"comments":[]}),
            json!({"comments":[{"id":1,"text":"test"}],"continuationToken":"again"}),
        ] {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .respond_with(ResponseTemplate::new(200).set_body_json(page))
                .up_to_n_times(2)
                .expect(1..=2)
                .mount(&server)
                .await;
            assert!(client(&server, suffix).get_comments(42).await.is_err());
        }
    }
}

#[tokio::test]
async fn standalone_cloud_comment_looks_up_the_project() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id":42,"fields":{"System.TeamProject":"Delivery"},"url":"https://example.test/42"
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(wiremock::matchers::path_regex(
            "(?i)/Delivery/_apis/wit/workitems/42/comments$",
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id":1,"text":"note","url":"https://example.test/1"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    AzureSdkClient::builder(server.uri(), "token", "org")
        .build()
        .unwrap()
        .add_comment(
            42,
            &azure_devops_client::Comment {
                id: None,
                author: None,
                text: "note".into(),
                created_at: None,
            },
        )
        .await
        .unwrap();
}
