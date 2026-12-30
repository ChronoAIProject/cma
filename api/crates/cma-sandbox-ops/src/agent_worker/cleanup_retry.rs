//! Qualify retry publication against the current numbered cleanup claim.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Agent, AgentStatus};

use super::cleanup_retry_rules::{
    admits_numbered_cleanup, allows_cleanup_retry_claim, cleanup_lease_expiry, CleanupIntent,
};

// formal: blocked — Convert a numbered claim's renewal timestamp, retaining expiry after the operation deadline. | SystemTime::checked_add and Duration | cleanup_lease_expiry proves the nonnegative Unix millisecond conversion. | cleanup_retry::cleanup_refuses_the_expiry_boundary_and_a_displaced_claim
fn cleanup_expiry(lease: &ActiveOpLease) -> Option<SystemTime> {
    let millis = cleanup_lease_expiry(lease.lease_until_ms)?;
    UNIX_EPOCH.checked_add(Duration::from_millis(millis))
}

// formal: blocked — Bind durable Stop or Delete status to its executing numbered operation. | layer2-core AgentStatus and major operation lease projections | admits_numbered_cleanup proves the only two admitted pairs and requires the executing phase. | cleanup_retry::cleanup_only_accepts_the_same_executing_intent
fn has_cleanup_operation(agent: &Agent) -> bool {
    agent.operation_lease().is_some_and(|lease| {
        let state = match agent.status {
            AgentStatus::Stopping => CleanupIntent::Stop,
            AgentStatus::Deleting => CleanupIntent::Delete,
            _ => CleanupIntent::Other,
        };
        let kind = match lease.op_kind {
            MajorOpKind::StopAgent => CleanupIntent::Stop,
            MajorOpKind::DeleteAgent => CleanupIntent::Delete,
            _ => CleanupIntent::Other,
        };
        admits_numbered_cleanup(state, kind, lease.phase == OpExecPhase::Executing)
    })
}

// formal: blocked — Admit metadata progress and forward claim renewal while all effect-bearing fields remain exact. | layer2-core Agent structural equality, SystemTime and ActiveOpLease::renews | allows_cleanup_retry_claim proves progress, holder and positive current fence. Domain lease_renews_rule proves exact immutable operation fields and monotone expiry. | cleanup_retry::cleanup_refuses_the_expiry_boundary_and_a_displaced_claim
pub fn same_cleanup_claim(claimed: &Agent, current: &Agent, holder: &str, now: SystemTime) -> bool {
    let Some(live) = current.operation_lease() else {
        return false;
    };
    if !has_cleanup_operation(claimed)
        || !allows_cleanup_retry_claim(
            (claimed.revision, claimed.conversation.last_seq),
            (current.revision, current.conversation.last_seq),
            &live.owner_member,
            holder,
            live.op_fence,
            current.operation_fence(),
            cleanup_expiry(live).is_some_and(|expiry| now < expiry),
        )
    {
        return false;
    }
    let mut normalized = current.clone();
    if let Some(initial) = claimed
        .operation_lease()
        .filter(|initial| live.renews(initial))
    {
        normalized.hydrate_operation_lease(Some(initial.clone()));
    }
    normalized.revision = claimed.revision;
    normalized.updated_at = claimed.updated_at.clone();
    normalized.title = claimed.title.clone();
    normalized.conversation.last_seq = claimed.conversation.last_seq;
    normalized == *claimed
}
