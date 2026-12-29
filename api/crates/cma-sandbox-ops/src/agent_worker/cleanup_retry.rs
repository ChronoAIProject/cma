//! Qualify retry publication against the current numbered cleanup claim.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Agent, AgentStatus};

fn cleanup_expiry(lease: &ActiveOpLease) -> Option<SystemTime> {
    // Stop and Delete still owe receiver finality after the initial operation deadline.
    let millis = u64::try_from(lease.lease_until_ms).ok()?;
    UNIX_EPOCH.checked_add(Duration::from_millis(millis))
}

fn has_cleanup_operation(agent: &Agent) -> bool {
    agent.operation_lease().is_some_and(|lease| {
        lease.phase == OpExecPhase::Executing
            && matches!(
                (agent.status, lease.op_kind),
                (AgentStatus::Stopping, MajorOpKind::StopAgent)
                    | (AgentStatus::Deleting, MajorOpKind::DeleteAgent)
            )
    })
}

pub(in crate::sandbox) fn same_cleanup_claim(
    claimed: &Agent,
    current: &Agent,
    holder: &str,
    now: SystemTime,
) -> bool {
    if !has_cleanup_operation(claimed)
        || current.revision < claimed.revision
        || current.conversation.last_seq < claimed.conversation.last_seq
        || current.operation_lease().is_none_or(|lease| {
            lease.owner_member != holder
                || lease.op_fence == 0
                || lease.op_fence != current.operation_fence()
                || cleanup_expiry(lease).is_none_or(|expiry| now >= expiry)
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
