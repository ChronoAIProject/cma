use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub partition: String,
    pub head_work: String,
    pub head_version: u64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub binding: Binding,
    pub request_id: String,
    pub reason: String,
    #[serde(default)]
    pub plan_digest: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub custody: String,
    pub binding: Binding,
    pub partition_hash: String,
    pub target: String,
    pub state: String,
    pub age_seconds: i64,
    pub queued_effect_count: usize,
    pub outstanding_quarantined_effects: usize,
    pub rollback_safe_after: String,
    pub lease_live: bool,
    pub guard_live: bool,
    pub eligible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<RecoveryHint>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct RecoveryHint {
    pub availability: String,
    pub outcome: String,
    pub action: String,
    pub reason: String,
}

impl RecoveryHint {
    pub(super) fn from_state(state: &str, authority_live: bool) -> Option<Self> {
        let (outcome, action, reason) = match state {
            "dispatch_unknown" => ("unknown", "inspect_only", "provider_receipt_unconfirmed"),
            "accepted_delivery_unknown" => {
                ("manual_required", "await_operator", "receipt_unconfirmed")
            }
            "accepted_delivery_partial" => ("partial", "await_operator", "partial_receipt"),
            "accepted_guard_unknown" | "effect_unknown" | "effect_abandoned_sending" => {
                ("manual_required", "await_operator", "effect_unconfirmed")
            }
            _ => return None,
        };
        let action = if authority_live {
            "inspect_only"
        } else {
            action
        };
        Some(Self {
            availability: "current".into(),
            outcome: outcome.into(),
            action: action.into(),
            reason: reason.into(),
        })
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub execution_version: u64,
    pub guard_version: u64,
    pub effect_version: Option<u64>,
    pub execution: Value,
    pub guard: Value,
    pub effect: Option<Value>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub kind: String,
    pub authority_key_id: u8,
    pub request: Request,
    pub target: String,
    pub disposition: String,
    pub timestamp: String,
    pub rollback_safe_after: String,
    pub prior_state: String,
    pub evidence: Vec<String>,
    pub evidence_sha256: String,
    pub owner: String,
    pub retained_until: i64,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Index {
    pub kind: String,
    pub deployment: String,
    pub audits: Vec<String>,
    pub deadlines: std::collections::BTreeMap<String, i64>,
    pub rollback_safe_after: Option<String>,
}
#[derive(Serialize)]
pub struct Inspection {
    pub outstanding_lane_items: usize,
    pub lanes: Vec<LaneView>,
    pub skipped: usize,
    pub truncated: bool,
    pub candidates: Vec<Candidate>,
    pub stalled: Vec<Stalled>,
    pub unreadable: Vec<Unreadable>,
    pub abandonments: Vec<Abandonment>,
    pub rollback_safe_after: Option<String>,
    pub outstanding_quarantined_effects: usize,
    pub members: Vec<crate::replicas::membership::MemberCapability>,
}
#[derive(Serialize)]
pub struct Stalled {
    pub binding: Binding,
    pub state: String,
    pub age_seconds: i64,
    pub event_expires_at: String,
    pub eligible_after: Option<String>,
    pub retained_until: String,
}
#[derive(Serialize)]
pub struct Abandonment {
    pub audit: String,
    pub target: String,
    pub rollback_safe_after: String,
    pub outstanding_effects: usize,
}
#[derive(Serialize)]
pub struct QueueItem {
    pub work: String,
    pub item: &'static str,
}
#[derive(Serialize)]
pub struct Preview {
    pub queue_depth: usize,
    pub queue_items: Vec<QueueItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_classification: Option<&'static str>,
    pub execution_version: u64,
    pub guard_id: String,
    pub guard_version: u64,
    pub item_version: u64,
    pub queued_effect_ids: Vec<String>,
    pub evidence_sha256: String,
    pub candidate: Candidate,
    pub plan_digest: String,
    pub changes: Vec<&'static str>,
    pub members: Vec<crate::replicas::membership::MemberCapability>,
}
pub fn utc(seconds: i64) -> Result<String, super::Error> {
    time::OffsetDateTime::from_unix_timestamp(seconds)
        .map_err(|_| super::Error::Corrupt)?
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| super::Error::Corrupt)
}

/// Read-only observations, never bindings that authorize operator release.
#[derive(Serialize)]
pub struct Unreadable {
    pub partition: String,
    pub partition_hash: String,
    pub head_version: Option<u64>,
    pub head_work: Option<String>,
    pub class: crate::replicas::diagnostics::Class,
    pub stage: crate::replicas::diagnostics::Stage,
    pub age_seconds: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custody: Option<String>,
}

#[derive(Serialize)]
pub struct LaneView {
    pub id: String,
    pub target: String,
    pub depth: usize,
    pub oldest_age_seconds: i64,
    pub lease_until_ms: Option<i64>,
    pub retained_until: String,
}

#[cfg(test)]
mod tests {
    use super::RecoveryHint;

    #[test]
    fn operator_projection_never_infers_a_success_or_grants_recovery_authority() {
        let missing = RecoveryHint::from_state("accepted_delivery_unknown", false).unwrap();
        assert_eq!(missing.outcome, "manual_required");
        assert_eq!(missing.action, "await_operator");
        let partial = RecoveryHint::from_state("accepted_delivery_partial", true).unwrap();
        assert_eq!(partial.outcome, "partial");
        assert_eq!(partial.action, "inspect_only");
        let start = RecoveryHint::from_state("dispatch_unknown", false).unwrap();
        assert_eq!(start.outcome, "unknown");
        assert_eq!(start.action, "inspect_only");
        assert!(RecoveryHint::from_state("accepted", false).is_none());
    }
}
