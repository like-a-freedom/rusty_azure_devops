//! T01 discovery use cases against a loopback REST backend.

use rusty_azure_devops::domain::pull_request::{
    ListBranchesParams, ListRepositoriesParams, PrReason,
};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::*;

#[tokio::test]
async fn saturated_read_gate_respects_each_operation_deadline() {
    use azure_devops_client::pull_request::{
        AzurePullRequestClient, PrClientErrorKind, PrRequestDeadline, PullRequestClient,
        PullRequestClientConfig,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::Duration;

    let server = MockServer::start().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    Mock::given(method("GET"))
        .and(path("/_apis/projects/Delivery"))
        .respond_with(move |_: &wiremock::Request| {
            seen.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(400))
                .set_body_json(json!({"id": PROJECT, "name": "Delivery"}))
        })
        .mount(&server)
        .await;
    let mut config = PullRequestClientConfig::new(server.uri(), PAT);
    fast_budget(2000)(&mut config);
    let client = Arc::new(AzurePullRequestClient::new(config).unwrap());
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let client = client.clone();
        tasks.push(tokio::spawn(async move {
            client.get_project("Delivery", client.deadline()).await
        }));
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while calls.load(Ordering::SeqCst) < 4 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("four requests reached the server");
    let started = tokio::time::Instant::now();
    let result = client
        .get_project(
            "Delivery",
            PrRequestDeadline::new(Duration::from_millis(80)),
        )
        .await;
    assert!(
        started.elapsed() < Duration::from_millis(250),
        "deadline did not bound gate wait"
    );
    assert_eq!(
        result.unwrap_err().kind(),
        PrClientErrorKind::DeadlineExceeded
    );
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    assert_eq!(
        calls.load(Ordering::SeqCst),
        4,
        "expired fifth request was dispatched"
    );
}

#[tokio::test]
async fn request_timeout_uses_budget_remaining_after_gate_wait() {
    use azure_devops_client::pull_request::{
        AzurePullRequestClient, PrRequestDeadline, PullRequestClient, PullRequestClientConfig,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::Duration;

    let server = MockServer::start().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    Mock::given(method("GET"))
        .and(path("/_apis/projects/Delivery"))
        .respond_with(move |_: &wiremock::Request| {
            seen.fetch_add(1, Ordering::SeqCst);
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(250))
                .set_body_json(json!({"id": PROJECT, "name": "Delivery"}))
        })
        .mount(&server)
        .await;
    let client = Arc::new(
        AzurePullRequestClient::new(PullRequestClientConfig::new(server.uri(), PAT)).unwrap(),
    );
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let client = client.clone();
        tasks.push(tokio::spawn(async move {
            client.get_project("Delivery", client.deadline()).await
        }));
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while calls.load(Ordering::SeqCst) < 4 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("four requests reached the server");
    let result = client
        .get_project(
            "Delivery",
            PrRequestDeadline::new(Duration::from_millis(375)),
        )
        .await;
    assert!(
        result.is_err(),
        "response after the operation deadline was accepted"
    );
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 5);
}

fn branch_fixtures(count: usize, prefix: &str) -> Vec<serde_json::Value> {
    (0..count)
        .map(|index| {
            let name = format!("refs/heads/{prefix}b-{index:03}");
            let mut id = String::from("0123456789abcdef0123456789abcdef01234567");
            // Vary the last character so every object id stays a valid SHA-1.
            let suffix = format!("{index:03x}");
            id.replace_range(37..40, &suffix);
            json!({"name": name, "objectId": id})
        })
        .collect()
}

#[tokio::test]
async fn scoped_cursor() {
    let server = MockServer::start().await;
    mount_project(&server, "6.0", "Delivery").await;
    let mut repositories = vec![repo(REPO_A, "repository-a"), repo(REPO_B, "repository-b")];
    for index in 0..118 {
        let id = format!("10000000-0000-4000-8000-{:012x}", index + 10);
        repositories.push(repo(&id, &format!("repository-{index:03}")));
    }
    mount_repositories(&server, "6.0", repositories_page(repositories)).await;
    mount_refs(
        &server,
        "6.0",
        REPO_A,
        "heads/release/",
        refs_page(branch_fixtures(120, "release/")),
    )
    .await;

    let operations = operations(&server, "6.0");
    let page = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: Some(50),
            cursor: None,
        })
        .await
        .expect("first page");
    assert_eq!(page.items.len(), 50);
    let cursor = page.next_cursor.expect("a continuation cursor");

    // The same cursor on the next page returns the following repositories.
    let second = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: Some(50),
            cursor: Some(cursor),
        })
        .await
        .expect("second page");
    assert_eq!(second.items.len(), 50);
    assert_ne!(second.items[0].id, page.items[0].id);

    // A cursor obtained in repository A must not disclose repository B.
    let repo_a = operations
        .list_branches(ListBranchesParams {
            project: "Delivery".to_string(),
            repository: REPO_A.to_string(),
            prefix: Some("release/".to_string()),
            limit: Some(50),
            cursor: None,
        })
        .await
        .expect("repo A branches");
    assert_eq!(repo_a.items.len(), 50);
    let repo_a_cursor = repo_a.next_cursor.expect("repo A cursor");

    // Any request to repository B's refs route would be a disclosure. The
    // mounted response is a redirect so following it would also be visible.
    let redirect = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/{PROJECT}/_apis/git/repositories/{REPO_B}/refs"
        )))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{}/steal", redirect.uri())),
        )
        .mount(&server)
        .await;

    let cross_repo = operations
        .list_branches(ListBranchesParams {
            project: "Delivery".to_string(),
            repository: REPO_B.to_string(),
            prefix: Some("release/".to_string()),
            limit: Some(50),
            cursor: Some(repo_a_cursor),
        })
        .await
        .expect_err("cross repository cursor must be refused");
    assert_eq!(cross_repo.reason, "invalid_input");

    let redirect_hits = server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.url.path().ends_with(&format!("/{REPO_B}/refs")))
        .count();
    assert_eq!(redirect_hits, 0);
    let followed = redirect.received_requests().await.unwrap_or_default().len();
    assert_eq!(followed, 0);
}

#[tokio::test]
async fn limit_bounds_and_second_page() {
    let server = MockServer::start().await;
    mount_project(&server, "7.1", "Delivery").await;
    let repositories = (0..120)
        .map(|index| {
            let id = format!("10000000-0000-4000-8000-{:012x}", index + 10);
            repo(&id, &format!("repository-{index:03}"))
        })
        .collect();
    mount_repositories(&server, "7.1", repositories_page(repositories)).await;
    let operations = operations(&server, "7.1");

    let one = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: Some(1),
            cursor: None,
        })
        .await
        .expect("limit 1");
    assert_eq!(one.items.len(), 1);
    assert!(one.next_cursor.is_some());

    let hundred = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: Some(100),
            cursor: one.next_cursor.clone(),
        })
        .await
        .expect("limit 100");
    assert_eq!(hundred.items.len(), 100);
    assert!(hundred.next_cursor.is_some());

    let tail = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: Some(100),
            cursor: hundred.next_cursor.clone(),
        })
        .await
        .expect("tail page");
    assert_eq!(tail.items.len(), 19);
    assert!(tail.next_cursor.is_none());

    let too_many = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: Some(101),
            cursor: None,
        })
        .await
        .expect_err("limit 101");
    assert_eq!(too_many.reason, PrReason::InvalidInput);

    let zero = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: Some(0),
            cursor: None,
        })
        .await
        .expect_err("limit 0");
    assert_eq!(zero.reason, PrReason::InvalidInput);
}

#[tokio::test]
async fn encoded_names_and_virtual_directory() {
    let server = MockServer::start().await;
    let project_name = "Vulnerability Research";
    let encoded_project = "Vulnerability%20Research";

    Mock::given(method("GET"))
        .and(path(format!(
            "/tfs/DefaultCollection/_apis/projects/{encoded_project}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": PROJECT,
            "name": project_name
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/tfs/DefaultCollection/{PROJECT}/_apis/git/repositories"
        )))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(repositories_page(vec![repo(REPO_A, "Team Repo")])),
        )
        .mount(&server)
        .await;

    let endpoint = format!("{}/tfs/DefaultCollection/", server.uri());
    let mut config = azure_devops_client::pull_request::PullRequestClientConfig::new(endpoint, PAT);
    config.api_version = Some("6.0".to_string());
    let client = std::sync::Arc::new(
        azure_devops_client::pull_request::AzurePullRequestClient::new(config)
            .expect("virtual directory client"),
    );
    let git: std::sync::Arc<dyn azure_devops_client::pull_request::PullRequestClient> =
        client.clone();
    let links: std::sync::Arc<dyn azure_devops_client::pull_request::PullRequestLinks> = client;
    let operations = rusty_azure_devops::PullRequestOperations::new(git, links);

    let page = operations
        .list_repositories(ListRepositoriesParams {
            project: project_name.to_string(),
            limit: None,
            cursor: None,
        })
        .await
        .expect("virtual directory discovery");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].name, "Team Repo");
    let requests = server.received_requests().await.unwrap_or_default();
    assert!(requests.iter().any(|request| {
        request
            .url
            .path()
            .starts_with("/tfs/DefaultCollection/_apis/projects/Vulnerability%20Research")
    }));
}

#[tokio::test]
async fn custom_ca_certificate_is_accepted() {
    let server = MockServer::start().await;
    mount_project(&server, "6.0", "Delivery").await;
    mount_repositories(
        &server,
        "6.0",
        repositories_page(vec![repo(REPO_A, "main-repo")]),
    )
    .await;
    let operations = operations_with(&server, "6.0", |config| {
        config.ca_cert = Some(ca_fixture());
    });
    let page = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: None,
            cursor: None,
        })
        .await
        .expect("CA configured client works");
    assert_eq!(page.items.len(), 1);
}

#[tokio::test]
async fn auth_and_throttling_failures_are_classified_without_leaking() {
    for (status, reason) in [
        (401, PrReason::Unauthenticated),
        (403, PrReason::AccessDenied),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(status).set_body_string(format!("leak {PAT}")))
            .mount(&server)
            .await;
        let operations = operations(&server, "6.0");
        let error = operations
            .list_repositories(ListRepositoriesParams {
                project: "Delivery".to_string(),
                limit: None,
                cursor: None,
            })
            .await
            .expect_err("auth failure");
        assert_eq!(error.reason, reason);
        assert!(!error.detail.contains(PAT));
        let config =
            azure_devops_client::pull_request::PullRequestClientConfig::new(server.uri(), PAT);
        let displayed = format!("{config:?} {error:?}");
        assert!(!displayed.contains(PAT));
        assert!(!error.detail.contains("leak"));
        assert_eq!(
            server.received_requests().await.unwrap_or_default().len(),
            1
        );
    }

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "3600"))
        .mount(&server)
        .await;
    let operations = operations_with(&server, "6.0", |config| {
        config.operation_budget = std::time::Duration::from_millis(200);
    });
    let error = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: None,
            cursor: None,
        })
        .await
        .expect_err("throttled");
    assert_eq!(error.reason, PrReason::Throttled);
    assert_eq!(error.retry_after_seconds, Some(3600));
    assert_eq!(
        server.received_requests().await.unwrap_or_default().len(),
        1
    );
}

#[tokio::test]
async fn read_replay_is_bounded_and_redirects_are_refused() {
    // One transient failure on a read replays at most once.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429))
        .expect(2)
        .mount(&server)
        .await;
    let operations = crate::support::operations(&server, "6.0");
    let error = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: None,
            cursor: None,
        })
        .await
        .expect_err("throttled after one replay");
    assert_eq!(error.reason, PrReason::Throttled);
    server.verify().await;

    // A 3xx is never followed.
    let redirect_target = MockServer::start().await;
    let redirect_server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{}/stolen", redirect_target.uri())),
        )
        .mount(&redirect_server)
        .await;
    let operations = crate::support::operations(&redirect_server, "6.0");
    let error = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: None,
            cursor: None,
        })
        .await
        .expect_err("redirect refused");
    assert_eq!(error.reason, PrReason::ConfigurationError);
    assert!(
        redirect_target
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty()
    );
    assert_eq!(
        redirect_server
            .received_requests()
            .await
            .unwrap_or_default()
            .len(),
        1
    );
}

#[tokio::test]
async fn oversized_responses_are_refused_before_decoding() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": PROJECT,
            "name": "Delivery",
            "padding": "x".repeat(1024)
        })))
        .mount(&server)
        .await;
    let operations = operations_with(&server, "6.0", |config| {
        config.max_body_bytes = 64;
    });
    let error = operations
        .list_repositories(ListRepositoriesParams {
            project: "Delivery".to_string(),
            limit: None,
            cursor: None,
        })
        .await
        .expect_err("oversized");
    assert_eq!(error.reason, PrReason::ResponseTooLarge);
    assert_eq!(
        server.received_requests().await.unwrap_or_default().len(),
        1
    );
}
