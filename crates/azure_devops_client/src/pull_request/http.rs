//! Bounded HTTP transport for the Azure Repos pull request REST surface.
//!
//! Mirrors the dashboard adapter's rules: URL segments — never string
//! concatenation; no redirects and no implicit retries; writes dispatch once;
//! a read may be replayed once inside the operation deadline; decoded bodies
//! are capped. Reads additionally share a four-permit concurrency gate.

use std::time::{Duration, SystemTime};

use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use url::Url;

use super::{
    PersonalAccessToken, PrClientError, PrClientErrorKind, PrMutation, PrRequestDeadline,
    PrWriteOutcome,
};

/// Hard cap on a decoded response body.
pub(crate) const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// Hard cap on a single HTTP request.
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Delay before the single allowed read replay when upstream says nothing.
const READ_REPLAY_DELAY: Duration = Duration::from_millis(100);

/// One outbound request, described as segments and query pairs.
pub(crate) struct Dispatch<'a> {
    pub(crate) context: &'static str,
    pub(crate) method: Method,
    pub(crate) segments: Vec<String>,
    pub(crate) query: Vec<(String, String)>,
    pub(crate) api_version: &'a str,
    pub(crate) json: Option<serde_json::Value>,
    pub(crate) content_type: Option<&'static str>,
    pub(crate) accept_bytes: bool,
    pub(crate) max_bytes: Option<usize>,
}

impl<'a> Dispatch<'a> {
    pub(crate) fn new(
        context: &'static str,
        method: Method,
        segments: Vec<String>,
        api_version: &'a str,
    ) -> Self {
        Self {
            context,
            method,
            segments,
            query: Vec::new(),
            api_version,
            json: None,
            content_type: None,
            accept_bytes: false,
            max_bytes: None,
        }
    }

    pub(crate) fn with_query(mut self, query: Vec<(String, String)>) -> Self {
        self.query = query;
        self
    }

    pub(crate) fn with_json(mut self, json: serde_json::Value) -> Self {
        self.json = Some(json);
        self.content_type = Some("application/json");
        self
    }

    pub(crate) fn with_json_patch(mut self, json: serde_json::Value) -> Self {
        self.json = Some(json);
        self.content_type = Some("application/json-patch+json");
        self
    }

    pub(crate) fn accept_bytes(mut self) -> Self {
        self.accept_bytes = true;
        self
    }

    pub(crate) fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = Some(max_bytes);
        self
    }
}

pub(crate) struct PrHttp {
    client: reqwest::Client,
    base: Url,
    pat: PersonalAccessToken,
    max_body_bytes: usize,
    read_gate: tokio::sync::Semaphore,
}

impl PrHttp {
    pub(crate) fn new(
        base: Url,
        pat: PersonalAccessToken,
        ca_cert: Option<&str>,
        max_body_bytes: usize,
    ) -> Result<Self, PrClientError> {
        let mut builder = reqwest::Client::builder()
            .read_timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never());
        if let Some(path) = ca_cert {
            let bytes = std::fs::read(path).map_err(|_| {
                PrClientError::new(
                    PrClientErrorKind::ConfigurationError,
                    "cannot read the custom CA certificate",
                )
            })?;
            let certificate = reqwest::Certificate::from_pem(&bytes)
                .or_else(|_| reqwest::Certificate::from_der(&bytes))
                .map_err(|_| {
                    PrClientError::new(
                        PrClientErrorKind::ConfigurationError,
                        "the custom CA certificate is neither PEM nor DER",
                    )
                })?;
            builder = builder.add_root_certificate(certificate);
        }
        let client = builder.build().map_err(|_| {
            PrClientError::new(
                PrClientErrorKind::ConfigurationError,
                "cannot build the pull request HTTP client",
            )
        })?;
        Ok(Self {
            client,
            base,
            pat,
            max_body_bytes,
            read_gate: tokio::sync::Semaphore::new(4),
        })
    }

    fn url(&self, dispatch: &Dispatch<'_>) -> Result<Url, PrClientError> {
        let mut url = self.base.clone();
        {
            let mut segments = url.path_segments_mut().map_err(|_| {
                PrClientError::new(
                    PrClientErrorKind::ConfigurationError,
                    "the collection base cannot accept path segments",
                )
            })?;
            segments.pop_if_empty();
            for segment in &dispatch.segments {
                segments.push(segment);
            }
        }
        let mut pairs = vec![("api-version".to_string(), dispatch.api_version.to_string())];
        pairs.extend(dispatch.query.iter().cloned());
        url.query_pairs_mut()
            .clear()
            .extend_pairs(pairs.iter().map(|(k, v)| (k, v)));
        Ok(url)
    }

    pub(crate) async fn read<T: DeserializeOwned>(
        &self,
        dispatch: &Dispatch<'_>,
        deadline: PrRequestDeadline,
    ) -> Result<T, PrClientError> {
        let (value, _) = self.read_with_continuation(dispatch, deadline).await?;
        Ok(value)
    }

    pub(crate) async fn read_with_continuation<T: DeserializeOwned>(
        &self,
        dispatch: &Dispatch<'_>,
        deadline: PrRequestDeadline,
    ) -> Result<(T, Option<String>), PrClientError> {
        let (_, continuation, body) = self.send(dispatch, deadline, false).await?;
        let parsed = serde_json::from_slice(&body).map_err(|_| {
            PrClientError::new(
                PrClientErrorKind::UnexpectedResponse,
                format!(
                    "{}: the response is not a readable object",
                    dispatch.context
                ),
            )
        })?;
        Ok((parsed, continuation))
    }

    pub(crate) async fn read_bytes(
        &self,
        dispatch: &Dispatch<'_>,
        deadline: PrRequestDeadline,
    ) -> Result<Vec<u8>, PrClientError> {
        let (_, _, body) = self.send(dispatch, deadline, false).await?;
        Ok(body)
    }

    pub(crate) async fn write<T: DeserializeOwned>(
        &self,
        dispatch: &Dispatch<'_>,
        deadline: PrRequestDeadline,
    ) -> Result<PrMutation<T>, PrClientError> {
        let (_, _, body) = self.send(dispatch, deadline, true).await?;
        Ok(match serde_json::from_slice(&body) {
            Ok(value) => PrMutation::Applied(value),
            Err(_) => PrMutation::AppliedWithoutResult,
        })
    }

    pub(crate) async fn write_no_content(
        &self,
        dispatch: &Dispatch<'_>,
        deadline: PrRequestDeadline,
    ) -> Result<(), PrClientError> {
        self.send(dispatch, deadline, true).await.map(|_| ())
    }

    async fn send(
        &self,
        dispatch: &Dispatch<'_>,
        deadline: PrRequestDeadline,
        write: bool,
    ) -> Result<(StatusCode, Option<String>, Vec<u8>), PrClientError> {
        let mut attempt = 0u8;
        loop {
            attempt += 1;
            deadline.request_timeout(write, dispatch.context)?;
            let url = self.url(dispatch)?;
            let permit = if write {
                None
            } else {
                Some(
                    tokio::time::timeout(deadline.remaining(), self.read_gate.acquire())
                        .await
                        .map_err(|_| {
                            PrClientError::new(
                                PrClientErrorKind::DeadlineExceeded,
                                format!("{}: the operation deadline expired", dispatch.context),
                            )
                        })?
                        .map_err(|_| {
                            PrClientError::new(
                                PrClientErrorKind::Transport,
                                format!("{}: the read gate is closed", dispatch.context),
                            )
                        })?,
                )
            };
            let timeout = deadline.request_timeout(write, dispatch.context)?;
            let mut request = self
                .client
                .request(dispatch.method.clone(), url)
                .timeout(timeout)
                .basic_auth("", Some(self.pat.expose_secret()));
            if dispatch.accept_bytes {
                request = request.header(reqwest::header::ACCEPT, "application/octet-stream");
            }
            if let Some(json) = &dispatch.json {
                let body = serde_json::to_vec(json).unwrap_or_default();
                let content_type = dispatch.content_type.unwrap_or("application/json");
                request = request
                    .header(reqwest::header::CONTENT_TYPE, content_type)
                    .body(body);
            }

            deadline.record_request();
            let result = tokio::time::timeout(timeout, request.send()).await;

            let error = match result {
                Ok(Ok(response)) => {
                    let status = response.status();
                    let retry_after = retry_after(&response);
                    let continuation = response
                        .headers()
                        .get("x-ms-continuationtoken")
                        .and_then(|value| value.to_str().ok())
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string);
                    if !status.is_success() {
                        classify_status(status, retry_after, dispatch.context, write)
                    } else {
                        let limit = dispatch
                            .max_bytes
                            .map_or(self.max_body_bytes, |limit| limit.min(self.max_body_bytes));
                        match self.read_body(response, dispatch.context, limit).await {
                            Ok(body) => return Ok((status, continuation, body)),
                            Err(_) if write => return Ok((status, continuation, Vec::new())),
                            Err(error) => error,
                        }
                    }
                }
                Ok(Err(error)) => classify_transport(error, dispatch.context, write),
                Err(_) => {
                    if write {
                        PrClientError::write_unknown(dispatch.context, "the request timed out")
                    } else {
                        PrClientError::new(
                            PrClientErrorKind::Timeout,
                            format!("{}: the request timed out", dispatch.context),
                        )
                    }
                }
            };
            drop(permit);

            if write || attempt >= 2 || !error.is_retryable() {
                return Err(error);
            }
            match replay_delay(&deadline, error.retry_after) {
                Some(delay) => tokio::time::sleep(delay).await,
                None => return Err(error),
            }
        }
    }

    async fn read_body(
        &self,
        mut response: reqwest::Response,
        context: &'static str,
        limit: usize,
    ) -> Result<Vec<u8>, PrClientError> {
        if let Some(length) = response.content_length()
            && length > limit as u64
        {
            return Err(too_large(context));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| classify_transport(error, context, false))?
        {
            if body.len() + chunk.len() > limit {
                return Err(too_large(context));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}

fn too_large(context: &'static str) -> PrClientError {
    PrClientError::new(
        PrClientErrorKind::ResponseTooLarge,
        format!("{context}: the response exceeds the supported size"),
    )
}

fn replay_delay(deadline: &PrRequestDeadline, retry_after: Option<Duration>) -> Option<Duration> {
    let delay = retry_after.unwrap_or(READ_REPLAY_DELAY);
    if deadline.remaining() > delay {
        Some(delay)
    } else {
        None
    }
}

fn retry_after(response: &reqwest::Response) -> Option<Duration> {
    let raw = response.headers().get(reqwest::header::RETRY_AFTER)?;
    let value = raw.to_str().ok()?.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let retry_at = httpdate::parse_http_date(value).ok()?;
    Some(
        retry_at
            .duration_since(SystemTime::now())
            .unwrap_or_default(),
    )
}

fn classify_status(
    status: StatusCode,
    retry_after: Option<Duration>,
    context: &'static str,
    write: bool,
) -> PrClientError {
    let status_kind = match status.as_u16() {
        400 => PrClientErrorKind::UpstreamRejected,
        401 => PrClientErrorKind::Unauthenticated,
        403 => PrClientErrorKind::AccessDenied,
        404 => PrClientErrorKind::NotFound,
        409 | 412 => PrClientErrorKind::Conflict,
        429 => PrClientErrorKind::Throttled,
        300..=399 => PrClientErrorKind::Redirect,
        code if (500..=599).contains(&code) => PrClientErrorKind::UpstreamUnavailable,
        _ => PrClientErrorKind::UpstreamRejected,
    };
    let kind = if write && (500..=599).contains(&status.as_u16()) {
        PrClientErrorKind::WriteOutcomeUnknown
    } else {
        status_kind
    };
    let outcome = if write {
        Some(match kind {
            PrClientErrorKind::WriteOutcomeUnknown => PrWriteOutcome::Unknown,
            _ => PrWriteOutcome::NotApplied,
        })
    } else {
        None
    };
    PrClientError::with_status(
        kind,
        status.as_u16(),
        format!("{context}: Azure DevOps answered HTTP {status}"),
    )
    .with_write_outcome(outcome)
    .with_retry_after(retry_after)
}

fn classify_transport(error: reqwest::Error, context: &'static str, write: bool) -> PrClientError {
    if write {
        return if error.is_connect() {
            PrClientError::new(
                PrClientErrorKind::UpstreamUnavailable,
                format!("{context}: the connection failed"),
            )
            .with_write_outcome(Some(PrWriteOutcome::NotApplied))
        } else {
            PrClientError::write_unknown(context, "the response was lost")
        };
    }
    let kind = if error.is_timeout() {
        PrClientErrorKind::Timeout
    } else {
        PrClientErrorKind::Transport
    };
    PrClientError::new(kind, format!("{context}: the request failed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_limits_match_the_contract() {
        assert_eq!(MAX_BODY_BYTES, 8 * 1024 * 1024);
        assert_eq!(REQUEST_TIMEOUT, Duration::from_secs(10));
    }
}
