//! Merge readiness and check evaluation DTOs and pure classifier.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::PrReason;

/// Overall merge readiness classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessState {
    Blocked,
    Unknown,
    Pending,
    NoKnownBlockers,
}

impl ReadinessState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blocked => "blocked",
            Self::Unknown => "unknown",
            Self::Pending => "pending",
            Self::NoKnownBlockers => "no_known_blockers",
        }
    }
}

impl PartialEq<&str> for ReadinessState {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

/// Classified readiness summary with reasons grouped by precedence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Readiness {
    pub state: ReadinessState,
    pub blockers: Vec<String>,
    pub unknowns: Vec<String>,
    pub pending: Vec<String>,
}

/// Error recorded for one independent check source without discarding other sources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SourceError {
    pub source: String,
    pub reason: PrReason,
    pub detail: String,
}

/// Whether a pull request status matches the latest iteration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatusFreshness {
    Current,
    Unknown,
}

/// Whether a pull request status is backed by an enabled blocking policy evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatusRequirement {
    Required,
    Optional,
    Unknown,
}

/// One current or standalone pull request status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CheckStatus {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iteration_id: Option<u32>,
    pub freshness: StatusFreshness,
    pub requirement: StatusRequirement,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_url: Option<String>,
}

/// One policy evaluation for the pull request CodeReview artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PolicyEvaluation {
    pub evaluation_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configuration_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_type_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_type_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_blocking: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_genre: Option<String>,
}

/// Full readiness report returned by `get_pull_request_checks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Checks {
    pub pull_request_id: u32,
    pub state: ReadinessState,
    pub readiness: Readiness,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_draft: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_commit_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_commit_id: Option<String>,
    pub head_stable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_iteration_id: Option<u32>,
    pub excluded_stale_statuses: u32,
    pub statuses: Vec<CheckStatus>,
    pub policy_evaluations: Vec<PolicyEvaluation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub statuses_error: Option<SourceError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_evaluations_error: Option<SourceError>,
    pub source_errors: Vec<SourceError>,
}

/// Parameters of `get_pull_request_checks`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct GetPullRequestChecksParams {
    /// Project name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub project: String,
    /// Repository name or GUID.
    #[schemars(length(min = 1, max = 128))]
    pub repository: String,
    /// Pull request ID.
    #[schemars(range(min = 1, max = 2147483647))]
    pub pull_request_id: u32,
}

/// Collected evidence passed into [`classify`].
#[derive(Debug, Clone, Default)]
pub struct Evidence {
    pub pr_status: Option<String>,
    pub is_draft: Option<bool>,
    pub merge_status: Option<String>,
    pub head_stable: bool,
    pub head_note: Option<String>,
    pub statuses_error: Option<SourceError>,
    pub policy_evaluations_error: Option<SourceError>,
    pub iterations_error: Option<SourceError>,
    pub policy_evaluations: Vec<PolicyEvaluation>,
}

/// Classify pull request readiness with strict precedence:
/// `blocked` > `unknown` > `pending` > `no_known_blockers`.
pub fn classify(evidence: &Evidence) -> Readiness {
    let mut blockers = Vec::new();
    let mut unknowns = Vec::new();
    let mut pending = Vec::new();

    match evidence.pr_status.as_deref() {
        Some("active") => {}
        Some(status) => blockers.push(format!("pull request status is {status}")),
        None => unknowns.push("pull request status is unavailable".to_string()),
    }

    match evidence.is_draft {
        Some(true) => blockers.push("pull request is a draft".to_string()),
        Some(false) => {}
        None => unknowns.push("pull request draft flag is unavailable".to_string()),
    }

    match evidence.merge_status.as_deref() {
        Some("succeeded") => {}
        Some("conflicts") => blockers.push("mergeStatus is conflicts".to_string()),
        Some("rejectedByPolicy") | Some("failure") => {
            if let Some(status) = evidence.merge_status.as_deref() {
                blockers.push(format!("mergeStatus is {status}"));
            }
        }
        Some("queued") => pending.push("mergeStatus is queued".to_string()),
        Some("notSet") | None => {
            unknowns.push("mergeStatus is notSet or unavailable".to_string());
        }
        Some(other) => {
            unknowns.push(format!("mergeStatus {other:?} is unrecognized"));
        }
    }

    if !evidence.head_stable {
        unknowns.push(evidence.head_note.clone().unwrap_or_else(|| {
            "source or target branch head is unstable or unverified".to_string()
        }));
    }

    if let Some(err) = &evidence.statuses_error {
        unknowns.push(format!("statuses read failed: {}", err.detail));
    }
    if let Some(err) = &evidence.policy_evaluations_error {
        unknowns.push(format!("policy evaluations read failed: {}", err.detail));
    }
    if let Some(err) = &evidence.iterations_error {
        unknowns.push(format!("iterations read failed: {}", err.detail));
    }

    for eval in &evidence.policy_evaluations {
        let label = eval
            .policy_type_name
            .as_deref()
            .or(eval.status_name.as_deref())
            .or(eval.configuration_id.as_deref())
            .or((!eval.evaluation_id.is_empty()).then_some(eval.evaluation_id.as_str()))
            .unwrap_or("unnamed policy");

        if eval.is_enabled == Some(false) {
            continue;
        }
        if eval.is_enabled.is_none() {
            unknowns.push(format!(
                "policy evaluation {label} is missing is_enabled metadata"
            ));
            continue;
        }
        match eval.is_blocking {
            None => {
                unknowns.push(format!(
                    "policy evaluation {label} is missing is_blocking metadata"
                ));
                continue;
            }
            Some(false) => continue,
            Some(true) => {}
        }

        match eval.status.as_deref() {
            Some("approved") | Some("notApplicable") => {}
            Some("queued") | Some("running") => {
                if let Some(status) = eval.status.as_deref() {
                    pending.push(format!("required policy {label} is {status}"));
                }
            }
            Some("rejected") | Some("broken") => {
                if let Some(status) = eval.status.as_deref() {
                    blockers.push(format!("required policy {label} is {status}"));
                }
            }
            Some(other) => {
                unknowns.push(format!(
                    "required policy {label} has unrecognized status {other:?}"
                ));
            }
            None => {
                unknowns.push(format!("required policy {label} has no status"));
            }
        }
    }

    let state = if !blockers.is_empty() {
        ReadinessState::Blocked
    } else if !unknowns.is_empty() {
        ReadinessState::Unknown
    } else if !pending.is_empty() {
        ReadinessState::Pending
    } else {
        ReadinessState::NoKnownBlockers
    };

    Readiness {
        state,
        blockers,
        unknowns,
        pending,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_evidence() -> Evidence {
        Evidence {
            pr_status: Some("active".to_string()),
            is_draft: Some(false),
            merge_status: Some("succeeded".to_string()),
            head_stable: true,
            head_note: None,
            statuses_error: None,
            policy_evaluations_error: None,
            iterations_error: None,
            policy_evaluations: Vec::new(),
        }
    }

    fn eval(
        status: Option<&str>,
        is_enabled: Option<bool>,
        is_blocking: Option<bool>,
    ) -> PolicyEvaluation {
        PolicyEvaluation {
            evaluation_id: "eval-1".to_string(),
            configuration_id: Some("10".to_string()),
            policy_type_id: None,
            policy_type_name: Some("Build".to_string()),
            status: status.map(str::to_string),
            is_enabled,
            is_blocking,
            details_url: None,
            context: None,
            status_name: None,
            status_genre: None,
        }
    }

    #[test]
    fn classify_table_precedence_and_states() {
        let mut ev = base_evidence();
        ev.policy_evaluations = vec![
            eval(Some("approved"), Some(true), Some(true)),
            eval(Some("notApplicable"), Some(true), Some(true)),
            eval(Some("rejected"), Some(true), Some(false)), // optional failure does not block
            eval(Some("broken"), Some(false), Some(true)),   // disabled does not block
        ];
        assert_eq!(classify(&ev).state, ReadinessState::NoKnownBlockers);

        // Pending when queued/running required policy or mergeStatus=queued
        let mut queued = base_evidence();
        queued.policy_evaluations = vec![eval(Some("queued"), Some(true), Some(true))];
        assert_eq!(classify(&queued).state, ReadinessState::Pending);

        let mut running = base_evidence();
        running.policy_evaluations = vec![eval(Some("running"), Some(true), Some(true))];
        assert_eq!(classify(&running).state, ReadinessState::Pending);

        let mut merge_queued = base_evidence();
        merge_queued.merge_status = Some("queued".to_string());
        assert_eq!(classify(&merge_queued).state, ReadinessState::Pending);

        // Unknown overrides pending
        let mut missing_blocking = queued.clone();
        missing_blocking
            .policy_evaluations
            .push(eval(Some("approved"), Some(true), None));
        assert_eq!(classify(&missing_blocking).state, ReadinessState::Unknown);

        let mut changed_head = queued.clone();
        changed_head.head_stable = false;
        assert_eq!(classify(&changed_head).state, ReadinessState::Unknown);

        let mut source_err = queued.clone();
        source_err.statuses_error = Some(SourceError {
            source: "statuses".to_string(),
            reason: PrReason::Unauthenticated,
            detail: "401".to_string(),
        });
        assert_eq!(classify(&source_err).state, ReadinessState::Unknown);

        // Blocked overrides unknown and pending
        let mut broken = missing_blocking.clone();
        broken
            .policy_evaluations
            .push(eval(Some("broken"), Some(true), Some(true)));
        assert_eq!(classify(&broken).state, ReadinessState::Blocked);

        let mut draft = missing_blocking.clone();
        draft.is_draft = Some(true);
        assert_eq!(classify(&draft).state, ReadinessState::Blocked);

        let mut inactive = missing_blocking;
        inactive.pr_status = Some("abandoned".to_string());
        assert_eq!(classify(&inactive).state, ReadinessState::Blocked);
    }
}
