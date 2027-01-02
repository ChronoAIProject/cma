//! Qualify retry publication against the current numbered cleanup claim.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cma_operation_runner::fenced_timeout::agent_cleanup_retry_rules::{
    cleanup_retry_metadata, CleanupAgentMetadata,
};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Agent};

fn cleanup_expiry(lease: &ActiveOpLease) -> Option<SystemTime> {
    // Stop and Delete still owe receiver finality after the initial operation deadline.
    let millis = u64::try_from(lease.lease_until_ms).ok()?;
    UNIX_EPOCH.checked_add(Duration::from_millis(millis))
}

fn cleanup_metadata(agent: &Agent) -> CleanupAgentMetadata<'_> {
    CleanupAgentMetadata {
        status: agent.status,
        revision: agent.revision,
        sequence: agent.conversation.last_seq,
        fence: agent.operation_fence(),
        lease: agent.operation_lease(),
    }
}

pub(in crate::sandbox) fn same_cleanup_claim(
    claimed: &Agent,
    current: &Agent,
    holder: &str,
    now: SystemTime,
) -> bool {
    let now_ns = current.operation_lease().and_then(cleanup_expiry).map(|_| {
        match now.duration_since(UNIX_EPOCH) {
            Ok(elapsed) => elapsed.as_nanos() as i128,
            Err(early) => -(early.duration().as_nanos() as i128),
        }
    });
    let Some(initial) = cleanup_retry_metadata(
        cleanup_metadata(claimed),
        cleanup_metadata(current),
        holder,
        now_ns,
    ) else {
        return false;
    };
    // Adopt display/log metadata and forward lease renewal. Work, stop authority,
    // settings, parent bindings, runtime and admitted input must stay exact.
    let mut normalized = current.clone();
    normalized.hydrate_operation_lease(Some(initial.clone()));
    normalized.revision = claimed.revision;
    normalized.updated_at = claimed.updated_at.clone();
    normalized.title = claimed.title.clone();
    normalized.conversation.last_seq = claimed.conversation.last_seq;
    normalized == *claimed
}
