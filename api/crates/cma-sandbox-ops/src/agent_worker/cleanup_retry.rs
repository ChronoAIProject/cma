//! Qualify retry publication against the current numbered cleanup claim.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Agent, AgentStatus};

use crate::operation_rules::cleanup_expiry_millis;

// formal: core — Convert the admitted nonnegative lease time to SystemTime with the platform range check | operation_rules::cleanup_expiry_millis
fn cleanup_expiry(lease: &ActiveOpLease) -> Option<SystemTime> {
    // Stop and Delete still owe receiver finality after the initial operation deadline.
    let millis = cleanup_expiry_millis(lease.lease_until_ms)?;
    UNIX_EPOCH.checked_add(Duration::from_millis(millis))
}

// formal: core — Project legacy Agent status and lease phase/kind into the exact cleanup qualification | operation_rules::cleanup_operation
fn has_cleanup_operation(agent: &Agent) -> bool {
    use crate::operation_rules::{cleanup_operation, CleanupAction};
    let status = match agent.status {
        AgentStatus::Stopping => CleanupAction::Stop,
        AgentStatus::Deleting => CleanupAction::Delete,
        _ => CleanupAction::Other,
    };
    let lease = agent.operation_lease().map(|lease| {
        let operation = match lease.op_kind {
            MajorOpKind::StopAgent => CleanupAction::Stop,
            MajorOpKind::DeleteAgent => CleanupAction::Delete,
            _ => CleanupAction::Other,
        };
        (lease.phase == OpExecPhase::Executing, operation)
    });
    cleanup_operation(status, lease)
}

// formal: blocked — Legacy Agent aggregate normalization and renewal equality; progress and lease qualification use proved rules | funding_reconciliation::worker_and_reconciliation_rules_preserve_refusal_precedence
pub fn same_cleanup_claim(claimed: &Agent, current: &Agent, holder: &str, now: SystemTime) -> bool {
    if !has_cleanup_operation(claimed)
        || !crate::operation_rules::observation_progress(
            (claimed.revision, claimed.conversation.last_seq),
            (current.revision, current.conversation.last_seq),
        )
        || current.operation_lease().is_none_or(|lease| {
            !crate::operation_rules::cleanup_lease(
                holder,
                &lease.owner_member,
                lease.op_fence,
                current.operation_fence(),
                cleanup_expiry(lease).map(|expiry| now.cmp(&expiry)),
            )
        })
    {
        return false;
    }
    // Adopt display/log metadata and forward lease renewal. Work, stop authority,
    // settings, parent bindings, runtime and admitted input must stay exact.
    let mut normalized = current.clone();
    if let (Some(initial), Some(live)) = (claimed.operation_lease(), current.operation_lease()) {
        if live.renews(initial) {
            normalized.hydrate_operation_lease(Some(initial.clone()));
        }
    }
    normalized.revision = claimed.revision;
    normalized.updated_at = claimed.updated_at.clone();
    normalized.title = claimed.title.clone();
    normalized.conversation.last_seq = claimed.conversation.last_seq;
    normalized == *claimed
}
