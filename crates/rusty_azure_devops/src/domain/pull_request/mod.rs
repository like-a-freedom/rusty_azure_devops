//! Domain contract for Azure Repos pull requests.
//!
//! These types are the shared vocabulary of the CLI and the MCP tools. They
//! validate scope, refs, object IDs and paging before a client call, and they
//! publish the same success/refusal envelope for both frontends.
//!
//! The published behavior is documented in `docs/pull-requests-design.md`.

pub mod authoring;
pub mod changes;
pub mod checks;
pub mod comments;
pub mod diff;
pub mod lifecycle;
pub mod links;
pub mod queries;
pub mod repositories;
pub mod reviewers;
pub mod threads;

pub use authoring::*;
pub use changes::*;
pub use checks::*;
pub use comments::*;
pub use diff::*;
pub use lifecycle::*;
pub use links::*;
pub use queries::*;
pub use repositories::*;
pub use reviewers::*;
pub use threads::*;

use std::fmt;

use azure_devops_client::pull_request::{
    PrClientError, PrClientErrorKind, PrWriteOutcome as ClientWriteOutcome,
};
use rmcp::schemars::{JsonSchema, Schema};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) use super::dashboard::NonNullableSchema;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Stable failure tokens shared by the CLI envelope and the MCP result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrReason {
    /// A field or flag the local contract rejects.
    InvalidInput,
    /// Endpoint, credential or configuration problem.
    ConfigurationError,
    /// The token was rejected.
    Unauthenticated,
    /// The token is valid but not allowed here.
    AccessDenied,
    /// The object is not visible in the addressed scope.
    NotFound,
    /// The object does not belong to the scope the caller asked for.
    ScopeUnverified,
    /// The caller must repeat explicit confirmation.
    ConfirmationRequired,
    /// A revision the write was based on is no longer current.
    RevisionConflict,
    /// The object reports no revision, so it cannot be edited safely.
    RevisionUnavailable,
    /// The configured REST profile is not one this build speaks.
    UnsupportedApiVersion,
    /// The profile cannot support the operation safely.
    UnsupportedOperation,
    /// Azure DevOps rejected the request.
    UpstreamRejected,
    /// Azure DevOps is unreachable or failing.
    UpstreamUnavailable,
    /// Azure DevOps asked the caller to slow down.
    Throttled,
    /// The upstream response is larger than supported.
    ResponseTooLarge,
    /// The write may or may not have been applied.
    WriteOutcomeUnknown,
    /// The write was applied but Azure DevOps did not describe the result.
    WriteResultUnavailable,
    /// An active pull request already exists for the branch pair.
    DuplicatePullRequest,
    /// The requested lifecycle transition is not valid from the current state.
    InvalidTransition,
    /// The source head moved since the caller observed it.
    StaleSource,
    /// The inline anchor no longer matches the reviewed revision.
    StaleAnchor,
    /// The authenticated identity could not be resolved.
    IdentityUnavailable,
    /// More than one matching link makes the target unsafe to edit.
    AmbiguousRelation,
    /// A policy blocks the requested operation.
    PolicyBlocked,
    /// Required checks are still running or incomplete.
    ChecksIncomplete,
    /// The merge has conflicts that need a new source commit.
    MergeConflict,
}

impl PrReason {
    /// The token as it appears on the wire result.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::ConfigurationError => "configuration_error",
            Self::Unauthenticated => "unauthenticated",
            Self::AccessDenied => "access_denied",
            Self::NotFound => "not_found",
            Self::ScopeUnverified => "scope_unverified",
            Self::ConfirmationRequired => "confirmation_required",
            Self::RevisionConflict => "revision_conflict",
            Self::RevisionUnavailable => "revision_unavailable",
            Self::UnsupportedApiVersion => "unsupported_api_version",
            Self::UnsupportedOperation => "unsupported_operation",
            Self::UpstreamRejected => "upstream_rejected",
            Self::UpstreamUnavailable => "upstream_unavailable",
            Self::Throttled => "throttled",
            Self::ResponseTooLarge => "response_too_large",
            Self::WriteOutcomeUnknown => "write_outcome_unknown",
            Self::WriteResultUnavailable => "write_result_unavailable",
            Self::DuplicatePullRequest => "duplicate_pull_request",
            Self::InvalidTransition => "invalid_transition",
            Self::StaleSource => "stale_source",
            Self::StaleAnchor => "stale_anchor",
            Self::IdentityUnavailable => "identity_unavailable",
            Self::AmbiguousRelation => "ambiguous_relation",
            Self::PolicyBlocked => "policy_blocked",
            Self::ChecksIncomplete => "checks_incomplete",
            Self::MergeConflict => "merge_conflict",
        }
    }

    /// The next step a caller can act on.
    pub fn hint(self) -> &'static str {
        match self {
            Self::InvalidInput => "Correct the named field or flag and retry.",
            Self::ConfigurationError => {
                "Check the endpoint, the personal access token and the CA settings."
            }
            Self::Unauthenticated => {
                "Check that the personal access token is valid and carries Code read (vso.code) for discovery and review, and Code read & write (vso.code_write) for pull request writes. On-prem servers may answer 401 when the scope is missing."
            }
            Self::AccessDenied => {
                "Check the token's permissions on the target project and repository: Code read (vso.code), Code read & write (vso.code_write), or Work Items read/write for artifact links."
            }
            Self::NotFound => {
                "Read the project, repository or pull request again; Azure DevOps may hide objects you cannot see."
            }
            Self::ScopeUnverified => {
                "Read the object again in the intended project and repository scope."
            }
            Self::ConfirmationRequired => {
                "Repeat the operation with the explicit confirmation flag or confirm=true."
            }
            Self::RevisionConflict => {
                "Read the object again and review the intended change before retrying."
            }
            Self::RevisionUnavailable => {
                "Use the web interface when the object reports no revision."
            }
            Self::UnsupportedApiVersion => {
                "Set ADO_API_VERSION to 6.0, 7.0 or 7.1 to match the target server."
            }
            Self::UnsupportedOperation => {
                "This profile does not support the operation safely; use the web interface."
            }
            Self::UpstreamRejected => "Fix the value Azure DevOps rejected and retry the request.",
            Self::UpstreamUnavailable => "Retry the read after the server recovers.",
            Self::Throttled => "Wait for the retry window before the next request.",
            Self::ResponseTooLarge => "Narrow the request so the response is smaller.",
            Self::WriteOutcomeUnknown => {
                "Read the target scope and look for the change before writing again."
            }
            Self::WriteResultUnavailable => "Read the object by ID to confirm the stored state.",
            Self::DuplicatePullRequest => {
                "Read the existing pull request for the branch pair, or use a different branch pair."
            }
            Self::InvalidTransition => {
                "Read the pull request status and use a transition from its current state."
            }
            Self::StaleSource => "Read the pull request and branch heads again before retrying.",
            Self::StaleAnchor => {
                "Read the latest iteration changes, then anchor to a current file and line."
            }
            Self::IdentityUnavailable => {
                "Check that the token can read connectionData on the configured collection."
            }
            Self::AmbiguousRelation => {
                "Read the WorkItem relations and resolve the duplicate Pull Request links manually."
            }
            Self::PolicyBlocked => {
                "Read the pull request checks and resolve the blocking policies before completing."
            }
            Self::ChecksIncomplete => {
                "Read the pull request checks and wait for required evaluations to finish."
            }
            Self::MergeConflict => {
                "Resolve the merge conflict in the source branch and push a new commit."
            }
        }
    }
}

impl PartialEq<&str> for PrReason {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

/// Whether a failed write was stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PrWriteOutcome {
    /// The request was refused before or by the server, so nothing changed.
    NotApplied,
    /// The request may or may not have been applied.
    Unknown,
    /// Azure DevOps acknowledged the change.
    Applied,
}

impl PrWriteOutcome {
    /// The token as it appears on the wire result.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotApplied => "not_applied",
            Self::Unknown => "unknown",
            Self::Applied => "applied",
        }
    }
}

impl From<ClientWriteOutcome> for PrWriteOutcome {
    fn from(outcome: ClientWriteOutcome) -> Self {
        match outcome {
            ClientWriteOutcome::NotApplied => Self::NotApplied,
            ClientWriteOutcome::Unknown => Self::Unknown,
            ClientWriteOutcome::Applied => Self::Applied,
        }
    }
}

/// A confirmed mutation: the stored data and what is known about the write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Write<T> {
    pub data: T,
    pub write_outcome: PrWriteOutcome,
}

impl<T> Write<T> {
    /// A write Azure DevOps acknowledged.
    pub fn applied(data: T) -> Self {
        Self {
            data,
            write_outcome: PrWriteOutcome::Applied,
        }
    }

    /// A request that was valid but changed nothing.
    pub fn unchanged(data: T) -> Self {
        Self {
            data,
            write_outcome: PrWriteOutcome::NotApplied,
        }
    }
}

/// A classified pull request failure with a stable token, a readable detail, a
/// next step and, for writes, what is known about the outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrError {
    pub reason: PrReason,
    pub detail: String,
    pub hint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write_outcome: Option<PrWriteOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u64>,
}

impl PrError {
    /// Build an error from a reason and a detail, filling the hint from the
    /// reason table.
    pub fn new(reason: PrReason, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
            hint: reason.hint().to_string(),
            write_outcome: None,
            retry_after_seconds: None,
        }
    }

    /// A field or flag the local contract rejects.
    pub fn invalid_input(field: &str, detail: impl fmt::Display) -> Self {
        Self::new(PrReason::InvalidInput, format!("{field}: {detail}"))
    }

    /// Attach the known write outcome.
    pub fn with_write_outcome(mut self, outcome: PrWriteOutcome) -> Self {
        self.write_outcome = Some(outcome);
        self
    }

    /// Replace the hint when a more specific next step is known.
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }
}

impl fmt::Display for PrError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.reason.as_str(), self.detail)
    }
}

impl std::error::Error for PrError {}

impl From<PrClientError> for PrError {
    fn from(error: PrClientError) -> Self {
        let reason = match error.kind() {
            PrClientErrorKind::InvalidArgument => PrReason::InvalidInput,
            PrClientErrorKind::ConfigurationError => PrReason::ConfigurationError,
            PrClientErrorKind::UnsupportedApiVersion => PrReason::UnsupportedApiVersion,
            PrClientErrorKind::UnsupportedOperation => PrReason::UnsupportedOperation,
            PrClientErrorKind::NotFound => PrReason::NotFound,
            PrClientErrorKind::Unauthenticated => PrReason::Unauthenticated,
            PrClientErrorKind::AccessDenied => PrReason::AccessDenied,
            PrClientErrorKind::Conflict => PrReason::RevisionConflict,
            PrClientErrorKind::Throttled => PrReason::Throttled,
            PrClientErrorKind::Redirect => PrReason::ConfigurationError,
            PrClientErrorKind::UpstreamRejected | PrClientErrorKind::UnexpectedResponse => {
                PrReason::UpstreamRejected
            }
            PrClientErrorKind::UpstreamUnavailable
            | PrClientErrorKind::Timeout
            | PrClientErrorKind::Transport
            | PrClientErrorKind::DeadlineExceeded => PrReason::UpstreamUnavailable,
            PrClientErrorKind::ResponseTooLarge => PrReason::ResponseTooLarge,
            PrClientErrorKind::WriteOutcomeUnknown => PrReason::WriteOutcomeUnknown,
            PrClientErrorKind::IdentityUnavailable => PrReason::IdentityUnavailable,
        };
        let mut mapped = Self::new(reason, error.detail().to_string());
        mapped.write_outcome = error.write_outcome().map(PrWriteOutcome::from);
        mapped.retry_after_seconds = error.retry_after().map(|value| value.as_secs());
        mapped
    }
}

// ---------------------------------------------------------------------------
// Tool result envelope
// ---------------------------------------------------------------------------

/// The single result shape both frontends publish.
///
/// Success is `{ok:true,data}`; failure is `{ok:false,reason,detail,hint,...}`.
/// Fields that do not apply are omitted rather than set to null, so one schema
/// covers both branches and the root stays an object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = distinguish_result_outcomes)]
pub struct PullRequestToolResult<T> {
    /// `true` for a success, `false` for a refused operation.
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "T")]
    data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PrReason")]
    reason: Option<PrReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    hint: Option<String>,
    /// Present for mutations, on success and on refusal.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PrWriteOutcome")]
    write_outcome: Option<PrWriteOutcome>,
    /// Present when Azure DevOps sent a usable `Retry-After`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    retry_after_seconds: Option<u64>,
}

fn distinguish_result_outcomes(schema: &mut Schema) {
    schema.insert(
        "oneOf".to_string(),
        serde_json::json!([
            {
                "required": ["data"],
                "properties": {
                    "ok": {"const": true},
                    "reason": false,
                    "detail": false,
                    "hint": false,
                    "retry_after_seconds": false
                }
            },
            {
                "required": ["reason", "detail", "hint"],
                "properties": {"ok": {"const": false}, "data": false}
            }
        ]),
    );
}

impl<T> PullRequestToolResult<T> {
    /// A successful operation.
    pub fn success(data: T) -> Self {
        Self {
            ok: true,
            data: Some(data),
            reason: None,
            detail: None,
            hint: None,
            write_outcome: None,
            retry_after_seconds: None,
        }
    }

    /// A successful mutation, with its write outcome beside the data.
    pub fn success_written(write: Write<T>) -> Self {
        Self {
            ok: true,
            data: Some(write.data),
            reason: None,
            detail: None,
            hint: None,
            write_outcome: Some(write.write_outcome),
            retry_after_seconds: None,
        }
    }

    /// A refused operation.
    pub fn failure(error: &PrError) -> Self {
        Self {
            ok: false,
            data: None,
            reason: Some(error.reason),
            detail: Some(error.detail.clone()),
            hint: Some(error.hint.clone()),
            write_outcome: error.write_outcome,
            retry_after_seconds: error.retry_after_seconds,
        }
    }
}

// ---------------------------------------------------------------------------
// Identity helpers
// ---------------------------------------------------------------------------

/// Lowercase a GUID and reject a nil or malformed value.
pub fn canonical_guid(value: &str, field: &str) -> Result<String, PrError> {
    let trimmed = value.trim();
    if !is_guid(trimmed) || is_nil_guid(trimmed) {
        return Err(PrError::invalid_input(
            field,
            "must be a non-nil GUID in 8-4-4-4-12 form",
        ));
    }
    Ok(trimmed.to_ascii_lowercase())
}

/// Return whether a value is a non-nil GUID.
pub fn is_non_nil_guid(value: &str) -> bool {
    is_guid(value) && !is_nil_guid(value)
}

fn is_guid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            *byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

fn is_nil_guid(value: &str) -> bool {
    value.bytes().all(|byte| byte == b'-' || byte == b'0')
}

// ---------------------------------------------------------------------------
// Paging and opaque cursors
// ---------------------------------------------------------------------------

/// Default page size for list operations.
pub const DEFAULT_PAGE_LIMIT: usize = 50;

/// Largest page this surface returns.
pub const MAX_PAGE_LIMIT: usize = 100;

/// Largest page offset a cursor may carry.
pub const MAX_CURSOR_OFFSET: usize = 1_000_000;

/// Longest cursor string accepted from a caller.
pub const MAX_CURSOR_BYTES: usize = 2048;

/// One page of a list, with an opaque continuation cursor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Opaque token for the next page; explicitly `null` on the last page.
    pub next_cursor: Option<String>,
}

/// Validate a caller-supplied page size, filling the default.
pub fn page_limit(limit: Option<u32>) -> Result<usize, PrError> {
    let limit = match limit {
        None => DEFAULT_PAGE_LIMIT,
        Some(value) => value as usize,
    };
    if limit == 0 || limit > MAX_PAGE_LIMIT {
        return Err(PrError::invalid_input(
            "limit",
            format!("must be between 1 and {MAX_PAGE_LIMIT}"),
        ));
    }
    Ok(limit)
}

/// What an opaque cursor is bound to. Any change to the operation, API
/// version, normalized scope or filter makes the cursor invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorBinding<'a> {
    pub operation: &'a str,
    pub api_version: &'a str,
    pub scope: &'a str,
    pub filter: Option<&'a str>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CursorPayload {
    v: u8,
    op: String,
    api: String,
    scope: String,
    filter: Option<String>,
    offset: usize,
}

const CURSOR_PREFIX: &str = "v1:";
const CURSOR_DIGEST_DOMAIN: &[u8] = b"azure-devops-pull-request-cursor-v1\n";
const CURSOR_CHECKSUM_BYTES: usize = 16;

/// Encode an opaque cursor for `binding` and `offset`.
pub fn encode_cursor(binding: &CursorBinding<'_>, offset: usize) -> String {
    let payload = CursorPayload {
        v: 1,
        op: binding.operation.to_string(),
        api: binding.api_version.to_string(),
        scope: binding.scope.to_string(),
        filter: binding.filter.map(str::to_string),
        offset,
    };
    let payload_json = serde_json::to_vec(&payload).unwrap_or_default();
    let digest = cursor_digest(&payload_json);
    format!(
        "{CURSOR_PREFIX}{}:{}",
        hex_encode(&payload_json),
        hex_encode(&digest[..CURSOR_CHECKSUM_BYTES])
    )
}

/// Decode and validate a cursor, returning the offset it carries.
pub fn decode_cursor(raw: &str, binding: &CursorBinding<'_>) -> Result<usize, PrError> {
    let invalid = |detail: &str| PrError::invalid_input("cursor", detail);
    if raw.is_empty()
        || raw.len() > MAX_CURSOR_BYTES
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(invalid(
            "must be an opaque cursor returned by a previous call",
        ));
    }
    let Some(rest) = raw.strip_prefix(CURSOR_PREFIX) else {
        return Err(invalid(
            "must be an opaque cursor returned by a previous call",
        ));
    };
    let Some((payload_hex, checksum_hex)) = rest.split_once(':') else {
        return Err(invalid(
            "must be an opaque cursor returned by a previous call",
        ));
    };
    if checksum_hex.contains(':') {
        return Err(invalid(
            "must be an opaque cursor returned by a previous call",
        ));
    }
    let payload_bytes = hex_decode(payload_hex)
        .ok_or_else(|| invalid("must be an opaque cursor returned by a previous call"))?;
    let checksum = hex_decode(checksum_hex)
        .ok_or_else(|| invalid("must be an opaque cursor returned by a previous call"))?;
    if checksum.len() != CURSOR_CHECKSUM_BYTES {
        return Err(invalid(
            "must be an opaque cursor returned by a previous call",
        ));
    }
    let digest = cursor_digest(&payload_bytes);
    if !constant_time_eq(&checksum, &digest[..CURSOR_CHECKSUM_BYTES]) {
        return Err(invalid("failed its integrity check"));
    }
    let payload: CursorPayload =
        serde_json::from_slice(&payload_bytes).map_err(|_| invalid("is malformed"))?;
    if payload.v != 1 {
        return Err(invalid("uses an unsupported cursor version"));
    }
    if payload.op != binding.operation
        || payload.api != binding.api_version
        || payload.scope != binding.scope
        || payload.filter.as_deref() != binding.filter
    {
        return Err(invalid(
            "does not belong to this scope, filter or API version",
        ));
    }
    if payload.offset > MAX_CURSOR_OFFSET {
        return Err(invalid("carries an offset outside the supported range"));
    }
    Ok(payload.offset)
}

fn cursor_digest(payload: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(CURSOR_DIGEST_DOMAIN);
    hasher.update(payload);
    hasher.finalize().into()
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right.iter())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn hex_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let high = hex_value(pair[0])?;
        let low = hex_value(pair[1])?;
        out.push((high << 4) | low);
    }
    Some(out)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding<'a>() -> CursorBinding<'a> {
        CursorBinding {
            operation: "list_repositories",
            api_version: "7.1",
            scope: "project:10000000-0000-4000-8000-000000000001",
            filter: None,
        }
    }

    #[test]
    fn cursor_round_trips_and_is_bound() {
        let cursor = encode_cursor(&binding(), 50);
        assert!(cursor.starts_with("v1:"));
        assert_eq!(decode_cursor(&cursor, &binding()).unwrap(), 50);
        assert_eq!(
            decode_cursor(
                &cursor,
                &CursorBinding {
                    api_version: "6.0",
                    ..binding()
                }
            )
            .unwrap_err()
            .reason,
            PrReason::InvalidInput
        );
        assert_eq!(
            decode_cursor(
                &cursor,
                &CursorBinding {
                    scope: "project:10000000-0000-4000-8000-000000000002",
                    ..binding()
                }
            )
            .unwrap_err()
            .reason,
            PrReason::InvalidInput
        );
    }

    #[test]
    fn cursor_rejects_tampering_and_garbage() {
        let cursor = encode_cursor(&binding(), 50);
        let mut tampered = cursor.clone();
        let last = tampered.pop().unwrap();
        tampered.push(if last == '0' { '1' } else { '0' });
        assert!(decode_cursor(&tampered, &binding()).is_err());
        for garbage in [
            "",
            "v1:",
            "v1:zz:aa",
            "https://example.com/?skip=50",
            "v2:00:00",
        ] {
            assert!(decode_cursor(garbage, &binding()).is_err(), "{garbage}");
        }
    }

    #[test]
    fn page_limit_defaults_and_bounds() {
        assert_eq!(page_limit(None).unwrap(), 50);
        assert_eq!(page_limit(Some(1)).unwrap(), 1);
        assert_eq!(page_limit(Some(100)).unwrap(), 100);
        assert_eq!(
            page_limit(Some(0)).unwrap_err().reason,
            PrReason::InvalidInput
        );
        assert_eq!(
            page_limit(Some(101)).unwrap_err().reason,
            PrReason::InvalidInput
        );
    }
}
