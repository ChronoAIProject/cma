//! Qualify retry publication against the current numbered cleanup claim.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use layer2_core::sandbox::{lifecycle::ActiveOpLease, Agent};

use crate::operation_rules::{cleanup_expiry_millis, cleanup_retry_custody, CleanupObservation};

// formal: core — Convert the admitted nonnegative lease time to SystemTime with the platform range check | operation_rules::cleanup_expiry_millis
fn cleanup_expiry(lease: &ActiveOpLease) -> Option<SystemTime> {
    // Stop and Delete still owe receiver finality after the initial operation deadline.
    let millis = cleanup_expiry_millis(lease.lease_until_ms)?;
    UNIX_EPOCH.checked_add(Duration::from_millis(millis))
}

// formal: no decision — Borrow the actual Agent stage, custody and progress fields.
fn observation(agent: &Agent) -> CleanupObservation<'_> {
    CleanupObservation {
        status: agent.status,
        lease: agent.operation_lease(),
        fence: agent.operation_fence(),
        revision: agent.revision,
        last_sequence: agent.conversation.last_seq,
    }
}

// formal: blocked — Check exact lease custody before comparing the Agent snapshot. | SystemTime and legacy Agent aggregate Eq | cleanup_retry_custody proves the actual phase, lease, progress and renewal. Comparing the remaining Agent fields still needs a Domain contract. | worker_custody::cleanup_retries_only_an_exact_current_authority
pub fn same_cleanup_claim(claimed: &Agent, current: &Agent, holder: &str, now: SystemTime) -> bool {
    let original = observation(claimed);
    let latest = observation(current);
    let expiry = latest
        .lease
        .and_then(cleanup_expiry)
        .map(|expiry| now.cmp(&expiry));
    if !cleanup_retry_custody(original, latest, holder, expiry) {
        return false;
    }
    // Adopt display/log metadata and forward lease renewal. Work, stop authority,
    // settings, parent bindings, runtime and admitted input must stay exact.
    let mut normalized = current.clone();
    normalized.hydrate_operation_lease(original.lease.cloned());
    normalized.revision = claimed.revision;
    normalized.updated_at = claimed.updated_at.clone();
    normalized.title = claimed.title.clone();
    normalized.conversation.last_seq = claimed.conversation.last_seq;
    normalized == *claimed
}
