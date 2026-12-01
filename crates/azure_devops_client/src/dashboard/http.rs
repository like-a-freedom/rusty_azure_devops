//! Transport for the dashboard REST surface: URL assembly, one-shot writes,
//! bounded reads and status classification.
//!
//! Rules this module enforces (spec §«Запись, полномочия и восстановление»):
//! - paths are built from URL segments, never from string concatenation;
//! - requests are never redirected (`reqwest::redirect::Policy::none()`);
//! - `reqwest`'s own protocol-nack retry is disabled (`reqwest::retry::never()`);
//! - a write is dispatched at most once — no retry, no auth-variant walk;
//! - a read may be replayed once on a transient failure, inside the deadline;
//! - a decoded body is capped, so a hostile or broken answer cannot exhaust memory.

use std::time::{Duration, SystemTime};

use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use url::Url;

use super::{
    DashboardClientError, DashboardClientErrorKind, Mutation, PersonalAccessToken, RequestDeadline,
    WriteOutcome,
};

/// Hard cap on a decoded response body (spec: 16 MiB after decoding).
pub(crate) const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Hard cap on a single HTTP request (spec: 8 s inside the operation budget).
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

/// Connect timeout: shorter than the request slice so a dead host fails as a
/// transport error instead of consuming the whole budget.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Delay before the single allowed read replay when upstream says nothing.
const READ_REPLAY_DELAY: Duration = Duration::from_millis(100);

/// One outbound request, described as segments and query pairs.
pub(crate) struct Dispatch<'a> {
    pub(crate) context: &'static str,
    pub(crate) method: Method,
    pub(crate) segments: Vec<String>,
    pub(crate) query: Vec<(&'a str, String)>,
    pub(crate) api_version: &'a str,
    pub(crate) json: Option<serde_json::Value>,
}

pub(crate) struct DashboardHttp {
    client: reqwest::Client,
    base: Url,
    pat: PersonalAccessToken,
    max_body_bytes: usize,
}

impl DashboardHttp {
    pub(crate) fn new(
        base: Url,
        pat: PersonalAccessToken,
        ca_cert: Option<&str>,
        max_body_bytes: usize,
    ) -> Result<Self, DashboardClientError> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never());
        if let Some(path) = ca_cert {
            let bytes = std::fs::read(path).map_err(|_| {
                DashboardClientError::new(
                    DashboardClientErrorKind::ConfigurationError,
                    "cannot read the custom CA certificate",
                )
            })?;
            let certificate = reqwest::Certificate::from_pem(&bytes)
                .or_else(|_| reqwest::Certificate::from_der(&bytes))
                .map_err(|_| {
                    DashboardClientError::new(
                        DashboardClientErrorKind::ConfigurationError,
                        "the custom CA certificate is neither PEM nor DER",
                    )
                })?;
            builder = builder.add_root_certificate(certificate);
        }
        let client = builder.build().map_err(|_| {
            DashboardClientError::new(
                DashboardClientErrorKind::ConfigurationError,
                "cannot build the dashboard HTTP client",
            )
        })?;
        Ok(Self {
            client,
            base,
            pat,
            max_body_bytes,
        })
    }

    /// Build the request URL from a validated base plus path segments.
    ///
    /// `path_segments_mut` percent-encodes every segment, so a project *name*
    /// can be passed where an ID is also accepted and can never add a path
    /// separator.
    fn url(&self, dispatch: &Dispatch<'_>) -> Result<Url, DashboardClientError> {
        let mut url = self.base.clone();
        {
            let mut segments = url.path_segments_mut().map_err(|_| {
                DashboardClientError::new(
                    DashboardClientErrorKind::ConfigurationError,
                    "the collection base cannot accept path segments",
                )
            })?;
            segments.pop_if_empty();
            for segment in &dispatch.segments {
                segments.push(segment);
            }
        }
        let mut query = format!("api-version={}", dispatch.api_version);
        for (key, value) in &dispatch.query {
            query.push('&');
            query.push_str(key);
            query.push('=');
            query.push_str(value);
        }
        url.set_query(Some(&query));
        Ok(url)
    }

    /// Read an object. One replay is allowed for a transient failure.
    pub(crate) async fn read<T: DeserializeOwned>(
        &self,
        dispatch: &Dispatch<'_>,
        deadline: RequestDeadline,
    ) -> Result<T, DashboardClientError> {
        let (_, body) = self.send(dispatch, deadline, false, true).await?;
        serde_json::from_slice(&body).map_err(|_| {
            DashboardClientError::new(
                DashboardClientErrorKind::UnexpectedResponse,
                format!(
                    "{}: the response is not a readable object",
                    dispatch.context
                ),
            )
        })
    }

    /// Send one write and decode the returned representation when there is one.
    ///
    /// A 2xx without a usable body is `applied` with no value: Azure DevOps
    /// confirmed the change even though it did not describe the result.
    pub(crate) async fn write<T: DeserializeOwned>(
        &self,
        dispatch: &Dispatch<'_>,
        deadline: RequestDeadline,
    ) -> Result<Mutation<T>, DashboardClientError> {
        let (_, body) = self.send(dispatch, deadline, true, true).await?;
        Ok(match serde_json::from_slice(&body) {
            Ok(value) => Mutation::Applied(value),
            Err(_) => Mutation::AppliedWithoutResult,
        })
    }

    /// Send one write whose response body is irrelevant (`DELETE`).
    ///
    /// Microsoft's own table says `200` with a body while its sample says `204`
    /// with none; both documented success responses are accepted.
    pub(crate) async fn write_no_content(
        &self,
        dispatch: &Dispatch<'_>,
        deadline: RequestDeadline,
    ) -> Result<(), DashboardClientError> {
        self.send(dispatch, deadline, true, false).await.map(|_| ())
    }

    async fn send(
        &self,
        dispatch: &Dispatch<'_>,
        deadline: RequestDeadline,
        write: bool,
        read_success_body: bool,
    ) -> Result<(StatusCode, Vec<u8>), DashboardClientError> {
        let mut attempt = 0u8;
        loop {
            attempt += 1;
            let timeout = deadline.request_timeout(write, dispatch.context)?;
            let url = self.url(dispatch)?;
            let mut request = self
                .client
                .request(dispatch.method.clone(), url)
                .timeout(timeout)
                .basic_auth("", Some(self.pat.expose_secret()));
            if let Some(json) = &dispatch.json {
                request = request.json(json);
            }

            deadline.record_request();
            let result = tokio::time::timeout(timeout, request.send()).await;

            let error = match result {
                Ok(Ok(response)) => {
                    let status = response.status();
                    let retry_after = retry_after(&response);
                    if !status.is_success() {
                        // The status alone classifies this response. Reading an
                        // error body could hide a write's unknown outcome behind
                        // a timeout or size-limit error.
                        classify_status(status, retry_after, dispatch.context, write)
                    } else if !read_success_body {
                        return Ok((status, Vec::new()));
                    } else {
                        // A success status confirms a write even when its
                        // representation is slow, malformed or too large.
                        match self.read_body(response, dispatch.context).await {
                            Ok(body) => return Ok((status, body)),
                            Err(_) if write => return Ok((status, Vec::new())),
                            Err(error) => error,
                        }
                    }
                }
                Ok(Err(error)) => classify_transport(error, dispatch.context, write),
                Err(_) => {
                    if write {
                        DashboardClientError::write_unknown(
                            dispatch.context,
                            "the request timed out",
                        )
                    } else {
                        DashboardClientError::new(
                            DashboardClientErrorKind::Timeout,
                            format!("{}: the request timed out", dispatch.context),
                        )
                    }
                }
            };

            // A write is dispatched once. Only a failed read is replayed, and
            // only while the operation deadline still has room for it.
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
    ) -> Result<Vec<u8>, DashboardClientError> {
        if let Some(length) = response.content_length()
            && length > self.max_body_bytes as u64
        {
            return Err(too_large(context));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| classify_transport(error, context, false))?
        {
            if body.len() + chunk.len() > self.max_body_bytes {
                return Err(too_large(context));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}

fn too_large(context: &'static str) -> DashboardClientError {
    DashboardClientError::new(
        DashboardClientErrorKind::ResponseTooLarge,
        format!("{context}: the response exceeds the supported size"),
    )
}

/// The delay before a read replay, or `None` when it would not fit the deadline.
fn replay_delay(deadline: &RequestDeadline, retry_after: Option<Duration>) -> Option<Duration> {
    let delay = retry_after.unwrap_or(READ_REPLAY_DELAY);
    if deadline.remaining() > delay {
        Some(delay)
    } else {
        None
    }
}

/// Parse `Retry-After` as delta-seconds or an HTTP date.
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

/// Map a status to a limited classification. The upstream body is never read:
/// it can carry server names, ACL hints and user content (spec §«Доступ»).
fn classify_status(
    status: StatusCode,
    retry_after: Option<Duration>,
    context: &'static str,
    write: bool,
) -> DashboardClientError {
    let status_kind = match status.as_u16() {
        400 => DashboardClientErrorKind::UpstreamRejected,
        401 => DashboardClientErrorKind::Unauthenticated,
        403 => DashboardClientErrorKind::AccessDenied,
        404 => DashboardClientErrorKind::NotFound,
        409 | 412 => DashboardClientErrorKind::Conflict,
        429 => DashboardClientErrorKind::Throttled,
        300..=399 => DashboardClientErrorKind::Redirect,
        code if (500..=599).contains(&code) => DashboardClientErrorKind::UpstreamUnavailable,
        _ => DashboardClientErrorKind::UpstreamRejected,
    };
    let kind = if write && (500..=599).contains(&status.as_u16()) {
        DashboardClientErrorKind::WriteOutcomeUnknown
    } else {
        status_kind
    };
    // A write the server answered is a write with a known outcome: a 4xx/5xx
    // status is a decisive answer, not a lost one. Only 5xx leaves the result
    // genuinely uncertain, because the change may have been persisted before
    // the failure.
    let outcome = if write {
        Some(match kind {
            DashboardClientErrorKind::WriteOutcomeUnknown => WriteOutcome::Unknown,
            _ => WriteOutcome::NotApplied,
        })
    } else {
        None
    };
    let error = DashboardClientError::with_status(
        kind,
        status.as_u16(),
        format!("{context}: Azure DevOps answered HTTP {status}"),
    );
    error
        .with_write_outcome(outcome)
        .with_retry_after(retry_after)
}

fn classify_transport(
    error: reqwest::Error,
    context: &'static str,
    write: bool,
) -> DashboardClientError {
    if write {
        // `is_connect` means the request never reached the server, so the
        // change cannot have been applied. Everything else may have been sent.
        return if error.is_connect() {
            DashboardClientError::new(
                DashboardClientErrorKind::UpstreamUnavailable,
                format!("{context}: the connection failed"),
            )
            .with_write_outcome(Some(WriteOutcome::NotApplied))
        } else {
            DashboardClientError::write_unknown(context, "the response was lost")
        };
    }
    let kind = if error.is_timeout() {
        DashboardClientErrorKind::Timeout
    } else {
        DashboardClientErrorKind::Transport
    };
    DashboardClientError::new(kind, format!("{context}: the request failed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// These limits are part of the published client contract; changing them
    /// also requires updating the contract and its verification.
    #[test]
    fn transport_limits_match_the_published_contract() {
        assert_eq!(MAX_BODY_BYTES, 16 * 1024 * 1024);
        assert_eq!(REQUEST_TIMEOUT, Duration::from_secs(8));
    }
}
