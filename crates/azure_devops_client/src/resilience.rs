use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use base64::Engine;

use crate::AzureError;

/// Boxed, send-safe future used by `OnPremFallback` so the trait stays
/// object-safe. Optional lifetime so adapters can borrow from `self` / args.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AzureError>> + Send + 'a>>;

/// Retry strategy: exposes a `RetryPolicy` callers apply to SDK reads.
/// Orthogonal to fallback — tests can inject one without the other.
pub trait RetryStrategy: Send + Sync + 'static {
    /// The retry policy the client should apply to transport operations. Callers
    /// use `policy.retry_async(...)` directly on their own typed futures.
    fn retry_policy(&self) -> &RetryPolicy;
}

/// On-prem HTTP fallback that bypasses the SDK. The adapter iterates API
/// versions and auth header variants. `None` for cloud URLs that never
/// fall back; `Some(ProductionFallback)` for on-prem.
pub trait OnPremFallback: Send + Sync + 'static {
    /// Direct HTTP GET that bypasses the SDK. Returns parsed JSON on success,
    /// `AzureError::Http(Fallback { errors })` if all attempts fail.
    fn get<'a>(&'a self, path: &'a str) -> BoxFuture<'a, serde_json::Value>;

    /// Like `get`, but overrides the `api-version` query parameter.
    fn get_with_api_version<'a>(
        &'a self,
        path: &'a str,
        api_version: &'a str,
    ) -> BoxFuture<'a, serde_json::Value>;

    /// POST a JSON body at an explicit api-version.
    ///
    /// The work item comments API only accepts `6.0-preview`, which the SDK's
    /// downgrade policy rewrites away, so writing a comment on-prem has to
    /// bypass the SDK the same way reading one does.
    fn post_json<'a>(
        &'a self,
        path: &'a str,
        api_version: &'a str,
        body: &'a serde_json::Value,
    ) -> BoxFuture<'a, serde_json::Value>;
}

/// Simple, reusable retry policy with exponential backoff and jitter.
/// Configurable via envs: `RT_RETRY_MAX`, `RT_BASE_DELAY_MS`.
#[derive(Clone, Default)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub base_delay: Duration,
}

impl RetryPolicy {
    /// Default: 3 retries, 100ms base delay.
    pub const DEFAULT_MAX_RETRIES: u32 = 3;
    pub const DEFAULT_BASE_DELAY_MS: u64 = 100;

    /// Build a RetryPolicy from environment variables:
    /// - `RT_RETRY_MAX` (default 3)
    /// - `RT_BASE_DELAY_MS` (default 100)
    pub fn from_env() -> Self {
        let max = std::env::var("RT_RETRY_MAX")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(Self::DEFAULT_MAX_RETRIES)
            .max(1);
        let ms = std::env::var("RT_BASE_DELAY_MS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(Self::DEFAULT_BASE_DELAY_MS)
            .max(1);
        Self {
            max_retries: max,
            base_delay: Duration::from_millis(ms),
        }
    }

    /// Retry an async operation with exponential backoff and jitter.
    /// The provided closure is invoked up to `max_retries + 1` times.
    pub async fn retry_async<F, Fut, T, E>(&self, mut f: F) -> Result<T, E>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        let mut attempt = 0u32;
        loop {
            match f().await {
                Ok(v) => return Ok(v),
                Err(e) => {
                    attempt += 1;
                    if attempt > self.max_retries {
                        return Err(e);
                    }
                    let max_delay = self.base_delay * (1u32 << attempt);
                    let max_ms = max_delay.as_millis() as u64;
                    let jitter = rand::random::<u64>() % (max_ms + 1);
                    let delay = Duration::from_millis(jitter.min(max_ms));
                    tokio::time::sleep(delay).await;
                }
            }
        }
    }
}

/// Production retry adapter: wraps a `RetryPolicy`.
pub struct ProductionRetry {
    retry: RetryPolicy,
}

impl ProductionRetry {
    pub fn new(retry: RetryPolicy) -> Self {
        Self { retry }
    }

    /// Build from environment variables.
    pub fn from_env() -> Self {
        Self::new(RetryPolicy::from_env())
    }
}

impl RetryStrategy for ProductionRetry {
    fn retry_policy(&self) -> &RetryPolicy {
        &self.retry
    }
}

pub(crate) fn parse_secure_endpoint(endpoint: &str) -> Result<url::Url, AzureError> {
    let endpoint_url = url::Url::parse(endpoint)
        .map_err(|_| AzureError::Config("invalid Azure DevOps endpoint URL".to_string()))?;
    if !endpoint_url.username().is_empty() || endpoint_url.password().is_some() {
        return Err(AzureError::Config(
            "Azure DevOps endpoint must not contain embedded credentials".to_string(),
        ));
    }
    let is_loopback_http = endpoint_url.scheme() == "http"
        && match endpoint_url.host() {
            Some(url::Host::Ipv4(address)) => address.is_loopback(),
            Some(url::Host::Ipv6(address)) => address.is_loopback(),
            Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
            None => false,
        };

    if endpoint_url.scheme() != "https" && !is_loopback_http {
        return Err(AzureError::Config(
            "Azure DevOps endpoint must use HTTPS; HTTP is allowed only for loopback endpoints"
                .to_string(),
        ));
    }

    Ok(endpoint_url)
}

/// HTTP transports used by WorkItem writes must not replay requests.
pub(crate) fn work_item_http_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_mins(1))
}

/// Production on-prem fallback for reads and Comment writes.
/// Holds a validated endpoint, PAT, and API versions needed to build requests.
pub struct ProductionFallback {
    endpoint: String,
    pat: String,
    api_versions: Vec<String>,
    http_client: Option<reqwest::Client>,
}

impl ProductionFallback {
    /// Create a fallback only for HTTPS or loopback HTTP endpoints.
    pub fn new(
        endpoint: impl Into<String>,
        pat: impl Into<String>,
        api_versions: Vec<String>,
    ) -> Result<Self, AzureError> {
        let endpoint = endpoint.into();
        parse_secure_endpoint(&endpoint)?;
        Ok(Self {
            endpoint,
            pat: pat.into(),
            api_versions,
            http_client: None,
        })
    }

    pub(crate) fn with_http_client(mut self, http_client: reqwest::Client) -> Self {
        self.http_client = Some(http_client);
        self
    }

    fn client_for_request(&self) -> Result<reqwest::Client, AzureError> {
        match &self.http_client {
            Some(client) => Ok(client.clone()),
            None => work_item_http_builder()
                .build()
                .map_err(|e| AzureError::Http(crate::http_error::HttpError::transport(e))),
        }
    }

    /// Build the URL for an on-prem fallback request, joining endpoint, path,
    /// and api-version with the correct query separator (`?` or `&`).
    fn on_prem_url(endpoint: &str, path: &str, api: &str) -> String {
        let sep = if path.contains('?') { '&' } else { '?' };
        format!(
            "{}/{}{}api-version={}",
            endpoint.trim_end_matches('/'),
            path,
            sep,
            api
        )
    }

    fn authorized(&self, request: reqwest::RequestBuilder, user: &str) -> reqwest::RequestBuilder {
        let auth = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{}", self.pat));
        request
            .header(reqwest::header::AUTHORIZATION, format!("Basic {auth}"))
            .header(
                reqwest::header::USER_AGENT,
                "azsdk-rust-devops_rust_api/0.32.0",
            )
            .header(reqwest::header::ACCEPT, "application/json; charset=utf-8")
    }

    /// Reads can try both Basic credentials and continue to other API versions.
    async fn read_json(
        &self,
        client: &reqwest::Client,
        path: &str,
        api_version: &str,
    ) -> Result<serde_json::Value, Vec<String>> {
        let url = Self::on_prem_url(&self.endpoint, path, api_version);
        let mut errors = Vec::new();
        for user in ["", "user"] {
            match self.authorized(client.get(&url), user).send().await {
                Err(_) => errors.push(format!("{api_version} -> request failed")),
                Ok(resp) if !resp.status().is_success() => {
                    errors.push(format!("{api_version} -> HTTP {}", resp.status()));
                }
                Ok(resp) => match resp.json().await {
                    Ok(value) => return Ok(value),
                    Err(_) => errors.push(format!("{api_version} -> invalid JSON response")),
                },
            }
        }
        Err(errors)
    }
}

impl OnPremFallback for ProductionFallback {
    fn get<'a>(&'a self, path: &'a str) -> BoxFuture<'a, serde_json::Value> {
        Box::pin(async move {
            let client = self.client_for_request()?;
            let mut errors: Vec<String> = Vec::new();
            for api in self.api_versions.iter() {
                match self.read_json(&client, path, api).await {
                    Ok(v) => return Ok(v),
                    Err(mut e) => errors.append(&mut e),
                }
            }
            Err(AzureError::Http(crate::http_error::HttpError::fallback(
                errors,
            )))
        })
    }

    fn get_with_api_version<'a>(
        &'a self,
        path: &'a str,
        api_version: &'a str,
    ) -> BoxFuture<'a, serde_json::Value> {
        Box::pin(async move {
            let client = self.client_for_request()?;
            self.read_json(&client, path, api_version)
                .await
                .map_err(|errors| AzureError::Http(crate::http_error::HttpError::fallback(errors)))
        })
    }

    fn post_json<'a>(
        &'a self,
        path: &'a str,
        api_version: &'a str,
        body: &'a serde_json::Value,
    ) -> BoxFuture<'a, serde_json::Value> {
        Box::pin(async move {
            let client = self.client_for_request()?;
            use crate::http_error::HttpError;
            let url = Self::on_prem_url(&self.endpoint, path, api_version);
            for user in ["", "user"] {
                let response = self
                    .authorized(client.post(&url).json(body), user)
                    .send()
                    .await
                    .map_err(|_| AzureError::Http(HttpError::WriteOutcomeUnknown))?;
                let status = response.status();
                if status.is_success() {
                    return Ok(response.json().await.unwrap_or(serde_json::Value::Null));
                }
                if matches!(status.as_u16(), 401 | 403) && user.is_empty() {
                    continue;
                }
                return Err(AzureError::Http(match status.as_u16() {
                    405 | 501 => HttpError::UnsupportedRoute,
                    404 => HttpError::NotFound,
                    400..=499 => {
                        HttpError::fallback(vec![format!("{api_version} -> HTTP {status}")])
                    }
                    _ => HttpError::WriteOutcomeUnknown,
                }));
            }
            Err(AzureError::Http(HttpError::WriteOutcomeUnknown))
        })
    }
}

/// No-op retry for tests: zero retries, immediate fail.
pub struct NoOpRetry;

impl RetryStrategy for NoOpRetry {
    fn retry_policy(&self) -> &RetryPolicy {
        const NOOP: RetryPolicy = RetryPolicy {
            max_retries: 0,
            base_delay: Duration::ZERO,
        };
        &NOOP
    }
}

/// No-op fallback for tests: always returns `AzureError::NotImplemented`.
pub struct NoOpFallback;

impl OnPremFallback for NoOpFallback {
    fn get<'a>(&'a self, _path: &'a str) -> BoxFuture<'a, serde_json::Value> {
        Box::pin(async { Err(AzureError::NotImplemented) })
    }
    fn post_json<'a>(
        &'a self,
        _path: &'a str,
        _api_version: &'a str,
        _body: &'a serde_json::Value,
    ) -> BoxFuture<'a, serde_json::Value> {
        Box::pin(async { Err(AzureError::NotImplemented) })
    }
    fn get_with_api_version<'a>(
        &'a self,
        _path: &'a str,
        _api_version: &'a str,
    ) -> BoxFuture<'a, serde_json::Value> {
        Box::pin(async { Err(AzureError::NotImplemented) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn retry_succeeds_after_retries() {
        let policy = RetryPolicy {
            max_retries: 3,
            base_delay: Duration::from_millis(1),
        };
        let calls = Arc::new(AtomicU32::new(0));
        let c = calls.clone();
        let result = policy
            .retry_async(move || {
                let c = c.clone();
                async move {
                    let prev = c.fetch_add(1, Ordering::SeqCst) + 1;
                    if prev < 3 { Err("fail") } else { Ok(42) }
                }
            })
            .await;
        assert_eq!(result.unwrap(), 42);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn retry_gives_up() {
        let policy = RetryPolicy {
            max_retries: 2,
            base_delay: Duration::from_millis(1),
        };
        let calls = Arc::new(AtomicU32::new(0));
        let c = calls.clone();
        let res = policy
            .retry_async(move || {
                let c = c.clone();
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Err::<(), &str>("permanent")
                }
            })
            .await;
        assert!(res.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn on_prem_url_without_query_params_appends_api_version_with_question_mark() {
        let url = ProductionFallback::on_prem_url(
            "https://tfs.example.com/tfs",
            "_apis/wit/workitems/123",
            "6.0",
        );
        assert_eq!(
            url,
            "https://tfs.example.com/tfs/_apis/wit/workitems/123?api-version=6.0"
        );
    }

    #[test]
    fn on_prem_url_with_query_params_appends_api_version_with_ampersand() {
        let url = ProductionFallback::on_prem_url(
            "https://tfs.example.com/tfs",
            "_apis/wit/workitems/123?fields=System.Id,System.Tags",
            "6.0",
        );
        assert_eq!(
            url,
            "https://tfs.example.com/tfs/_apis/wit/workitems/123?fields=System.Id,System.Tags&api-version=6.0"
        );
    }

    #[test]
    fn on_prem_url_with_multiple_query_params_appends_api_version_with_ampersand() {
        let url = ProductionFallback::on_prem_url(
            "https://tfs.example.com/tfs",
            "_apis/wit/workitems/123?fields=System.Id&expand=relations",
            "7.0",
        );
        assert_eq!(
            url,
            "https://tfs.example.com/tfs/_apis/wit/workitems/123?fields=System.Id&expand=relations&api-version=7.0"
        );
    }

    #[test]
    fn on_prem_url_trims_trailing_slash_from_endpoint() {
        let url = ProductionFallback::on_prem_url(
            "https://tfs.example.com/tfs/",
            "_apis/projects",
            "6.0",
        );
        assert_eq!(
            url,
            "https://tfs.example.com/tfs/_apis/projects?api-version=6.0"
        );
    }

    #[test]
    fn noop_retry_policy_is_zero() {
        let r = NoOpRetry.retry_policy();
        assert_eq!(r.max_retries, 0);
    }

    #[tokio::test]
    async fn noop_fallback_returns_not_implemented() {
        let result = NoOpFallback.get("_apis/projects").await;
        std::assert_matches!(result, Err(AzureError::NotImplemented));
    }

    #[test]
    fn retry_from_env_uses_defaults_when_no_env_vars() {
        let policy = RetryPolicy::from_env();
        assert_eq!(policy.max_retries, RetryPolicy::DEFAULT_MAX_RETRIES);
        assert_eq!(
            policy.base_delay,
            Duration::from_millis(RetryPolicy::DEFAULT_BASE_DELAY_MS)
        );
    }

    #[test]
    fn retry_from_env_uses_env_vars() {
        unsafe {
            std::env::set_var("RT_RETRY_MAX", "5");
            std::env::set_var("RT_BASE_DELAY_MS", "200");
        }
        let policy = RetryPolicy::from_env();
        assert_eq!(policy.max_retries, 5);
        assert_eq!(policy.base_delay, Duration::from_millis(200));
        unsafe {
            std::env::remove_var("RT_RETRY_MAX");
            std::env::remove_var("RT_BASE_DELAY_MS");
        }
    }

    #[test]
    fn production_retry_new_stores_values() {
        let p = ProductionRetry::new(RetryPolicy {
            max_retries: 5,
            base_delay: Duration::from_millis(50),
        });
        assert_eq!(p.retry.max_retries, 5);
        assert_eq!(p.retry.base_delay, Duration::from_millis(50));
    }

    #[test]
    fn production_retry_implements_retry_strategy() {
        let p = ProductionRetry::new(RetryPolicy {
            max_retries: 2,
            base_delay: Duration::ZERO,
        });
        let strategy: &dyn RetryStrategy = &p;
        let policy = strategy.retry_policy();
        assert_eq!(policy.max_retries, 2);
    }

    #[tokio::test]
    async fn fallback_get_error_does_not_expose_pat_or_response_body() {
        let mock = MockServer::start().await;
        let pat = "synthetic-pat-for-regression-test";
        let response_body = "synthetic-fallback-response-body";
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(401).set_body_string(response_body))
            .mount(&mock)
            .await;

        let fallback = ProductionFallback::new(mock.uri(), pat, vec!["6.0".into()])
            .expect("loopback HTTP mock endpoint");
        let error = fallback
            .get("_apis/projects")
            .await
            .unwrap_err()
            .to_string();

        assert!(
            !error.contains(pat),
            "fallback error exposed the configured PAT"
        );
        assert!(
            !error.contains(response_body),
            "fallback error echoed server response data"
        );
    }

    #[tokio::test]
    async fn fallback_get_with_api_version_error_does_not_expose_pat_or_response_body() {
        let mock = MockServer::start().await;
        let pat = "synthetic-pat-for-regression-test";
        let response_body = "synthetic-fallback-response-body";
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(401).set_body_string(response_body))
            .mount(&mock)
            .await;

        let fallback =
            ProductionFallback::new(mock.uri(), pat, vec![]).expect("loopback HTTP mock endpoint");
        let error = fallback
            .get_with_api_version("_apis/wit/workitems/42/comments", "6.0-preview")
            .await
            .unwrap_err()
            .to_string();

        assert!(
            !error.contains(pat),
            "fallback error exposed the configured PAT"
        );
        assert!(
            !error.contains(response_body),
            "fallback error echoed server response data"
        );
    }

    #[test]
    fn retry_policy_has_min_one() {
        unsafe {
            std::env::set_var("RT_RETRY_MAX", "0");
            std::env::set_var("RT_BASE_DELAY_MS", "0");
        }
        let policy = RetryPolicy::from_env();
        assert_eq!(policy.max_retries, 1);
        assert_eq!(policy.base_delay, Duration::from_millis(1));
        unsafe {
            std::env::remove_var("RT_RETRY_MAX");
            std::env::remove_var("RT_BASE_DELAY_MS");
        }
    }
}
