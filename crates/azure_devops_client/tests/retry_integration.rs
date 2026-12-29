use azure_devops_client::AzureDevOpsClient;
use azure_devops_client::AzureSdkClient;
use std::time::Duration;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn retry_respects_retry_after_and_sleeps() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/org/_apis/projects"))
        .respond_with(ResponseTemplate::new(429).append_header("Retry-After", "1"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/org/_apis/projects"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({"count":0,"value":[]})),
        )
        .expect(1)
        .mount(&server)
        .await;

    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .build()
        .expect("loopback HTTP mock endpoint");
    let start = std::time::Instant::now();
    let res = client.list_projects().await;
    let elapsed = start.elapsed();
    assert!(res.unwrap().is_empty());
    // should have respected Retry-After (at least ~1s)
    assert!(elapsed >= Duration::from_secs(1));
}

#[tokio::test]
async fn wiql_retry_and_succeeds() {
    let server = MockServer::start().await;
    // Respond with 429 and Retry-After 1
    Mock::given(method("POST"))
        .and(path("/org/proj/_apis/wit/wiql"))
        .respond_with(ResponseTemplate::new(429).append_header("Retry-After", "1"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/org/proj/_apis/wit/wiql"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({"workItems":[{"id":42,"url":"https://example.test/42"}]}),
        ))
        .expect(1)
        .mount(&server)
        .await;

    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .build()
        .expect("loopback HTTP mock endpoint");
    let start = std::time::Instant::now();
    let res = client.query_wiql("proj", "select *", 10).await;
    let elapsed = start.elapsed();
    assert_eq!(res.unwrap(), [42]);
    assert!(elapsed >= Duration::from_secs(1));
}

#[tokio::test]
async fn retry_stops_when_transient_failure_becomes_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/org/_apis/projects"))
        .respond_with(ResponseTemplate::new(500).append_header("x-ms-retry-after-ms", "1"))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/org/_apis/projects"))
        .respond_with(ResponseTemplate::new(404))
        .expect(1)
        .mount(&server)
        .await;

    let client = AzureSdkClient::builder(server.uri(), "token", "org")
        .retry(std::sync::Arc::new(azure_devops_client::NoOpRetry))
        .build()
        .expect("loopback HTTP mock endpoint");
    let res = client.list_projects().await;
    std::assert_matches!(
        res,
        Err(azure_devops_client::AzureError::Http(
            azure_devops_client::HttpError::NotFound
        ))
    );
}
