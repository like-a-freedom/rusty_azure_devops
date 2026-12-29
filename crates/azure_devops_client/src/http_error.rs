//! Classifying wrapper that turns the coarse `azure_core::Error` enumeration
//! into a structured `HttpError` carried inside `AzureError::Http`.
//!
//! The adapter discards raw upstream values. Write failures are classified separately
//! so that potentially applied operations are never treated as retryable reads.

use thiserror::Error;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum HttpError {
    /// Generic transport failure (connect, IO, credential, "other") that is
    /// typically safe to retry.
    #[error("{0}")]
    Transport(String),
    /// Retries exhausted. Carries the last error message.
    #[error("timeout after retries: {0}")]
    Timeout(String),
    /// Azure rejected the request before applying a change.
    #[error("Azure DevOps rejected the request. Check field values and permissions.")]
    Rejected,
    /// HTTP 404.
    #[error("not found")]
    NotFound,
    /// HTTP 409 or 412 — revision conflict. Should not be retried.
    #[error("conflict (rev mismatch?)")]
    Conflict,
    /// The Azure SDK failed to parse the response body. On on-prem servers this
    /// is the heuristic that triggers the empty-project retry in the client.
    #[error("{0}")]
    Decode(String),
    /// On-prem HTTP fallback exhausted every (api-version × auth-variant)
    /// combination; the `Vec` collects the per-attempt errors for diagnostics.
    #[error("fallback attempts failed: {}", errors.join("; "))]
    Fallback { errors: Vec<String> },
    /// A write may have been applied even though its response was not usable.
    #[error("write outcome unknown; inspect the work item or comments before retrying")]
    WriteOutcomeUnknown,
    /// The comments endpoint explicitly reported that its route is unsupported.
    #[error("comments route unsupported")]
    UnsupportedRoute,
}

impl HttpError {
    /// Construct from a generic message — used by `AzureErrorExt` and a few
    /// in-crate sites that produce a `Transport`-style error without going
    /// through `azure_core` (e.g. `reqwest::Client::builder().build()`).
    pub fn transport(msg: impl ToString) -> Self {
        Self::Transport(msg.to_string())
    }

    /// Construct from a generic decode message — used inside `client.rs`
    /// for the heuristic-covered SDK parse errors that previously went through
    /// `is_heuristic_sdk_error`.
    pub fn decode(msg: impl ToString) -> Self {
        Self::Decode(msg.to_string())
    }

    /// Construct a Fallback from the collected per-attempt errors.
    pub fn fallback(errors: Vec<String>) -> Self {
        Self::Fallback { errors }
    }
}
