//! Shared loopback harness for pull request integration tests.

use std::sync::Arc;
use std::time::Duration;

use azure_devops_client::pull_request::{
    AzurePullRequestClient, PullRequestClient, PullRequestClientConfig, PullRequestLinks,
};
use rusty_azure_devops::PullRequestOperations;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
pub const REPO_A: &str = "10000000-0000-4000-8000-000000000002";
pub const REPO_B: &str = "10000000-0000-4000-8000-000000000003";
pub const PAT: &str = "fixture-secret-pat";

pub fn operations(server: &MockServer, version: &str) -> PullRequestOperations {
    operations_with(server, version, |_| {})
}

pub fn operations_with(
    server: &MockServer,
    version: &str,
    configure: impl FnOnce(&mut PullRequestClientConfig),
) -> PullRequestOperations {
    let mut config = PullRequestClientConfig::new(server.uri(), PAT);
    config.api_version = Some(version.to_string());
    configure(&mut config);
    let client = Arc::new(AzurePullRequestClient::new(config).expect("pull request client"));
    let git: Arc<dyn PullRequestClient> = client.clone();
    let links: Arc<dyn PullRequestLinks> = client;
    PullRequestOperations::new(git, links)
}

pub fn repo(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "defaultBranch": "refs/heads/main",
        "webUrl": format!("https://example.invalid/{name}"),
        "project": {"id": PROJECT, "name": "Delivery"}
    })
}

pub fn repositories_page(repositories: Vec<Value>) -> Value {
    json!({"count": repositories.len(), "value": repositories})
}

#[allow(dead_code)]
pub fn branch(name: &str, object_id: char) -> Value {
    json!({
        "name": name,
        "objectId": object_id.to_string().repeat(40),
    })
}

pub fn refs_page(refs: Vec<Value>) -> Value {
    json!({"count": refs.len(), "value": refs})
}

pub async fn mount_project(server: &MockServer, version: &str, selector: &str) {
    Mock::given(method("GET"))
        .and(path(format!("/_apis/projects/{selector}")))
        .and(query_param("api-version", version))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": PROJECT,
            "name": "Delivery"
        })))
        .mount(server)
        .await;
}

pub async fn mount_repositories(server: &MockServer, version: &str, body: Value) {
    let project = PROJECT;
    Mock::given(method("GET"))
        .and(path(format!("/{project}/_apis/git/repositories")))
        .and(query_param("api-version", version))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

pub async fn mount_refs(
    server: &MockServer,
    version: &str,
    repository: &str,
    filter: &str,
    body: Value,
) {
    let project = PROJECT;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{project}/_apis/git/repositories/{repository}/refs"
        )))
        .and(query_param("api-version", version))
        .and(query_param("filter", filter))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

pub fn ca_fixture() -> String {
    format!(
        "{}/tests/fixtures/synthetic-ca.pem",
        env!("CARGO_MANIFEST_DIR")
    )
}

#[allow(dead_code)]
pub fn fast_budget(milliseconds: u64) -> impl FnOnce(&mut PullRequestClientConfig) {
    move |config: &mut PullRequestClientConfig| {
        config.operation_budget = Duration::from_millis(milliseconds)
    }
}
