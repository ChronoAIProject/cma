//! Bind receiver placement to CMA's current routing snapshot and diagnostics.

use cma_sandbox_ops::worker::receiver_placement::{assigns_shard, held_deadline, loss_reason};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::SandboxId;
use tokio::time::Instant;

use super::ReceiverScope;
use crate::agent_manager::shard_router::DispatchRouting;

pub(super) use cma_sandbox_ops::worker::receiver_placement::while_held;

impl ReceiverScope {
    // formal: core — Observe the lease member's current placement. | held_placement
    pub(super) fn placement_deadline(&self) -> Option<Instant> {
        held_placement(
            &self.routing,
            &self.candidate,
            &self.claim.lease.owner_member,
        )
    }

    // formal: core — Use the current scope and the original lease member. | cma_sandbox_ops::worker::receiver_placement::assigns_shard
    pub(super) fn holds_shard(&self, scope: &WorkScope<'_>) -> bool {
        assigns_shard(scope, &self.candidate, &self.claim.lease.owner_member)
    }

    // formal: blocked — Observe current placement and emit the existing warning. | DispatchRouting, clock and tracing | cma_sandbox_ops::worker::receiver_placement::loss_reason | running_effect_stops_when_its_shard_moves_to_another_member
    pub(super) fn placement_ended(&self, current_revision: u64) {
        let view = self.routing.snapshot(Instant::now());
        let reason = loss_reason(
            view.as_ref().and_then(|view| view.work_scope()),
            &self.candidate,
            &self.claim.lease.owner_member,
        );
        tracing::warn!(
            sandbox_id = %self.claim.sandbox_id,
            op_id = %self.claim.lease.op_id,
            op_fence = self.claim.lease.op_fence,
            placement_revision = self.candidate.placement_revision,
            current_placement_revision = current_revision,
            reason,
            "Sandbox operation effect ended with its placement"
        );
    }
}

/// The current placement deadline while that placement assigns the claimed
/// shard to `member`, the holder of the operation lease. A newer revision that
/// keeps the shard here does not end a running effect. No other member can
/// claim the live lease until this member releases it after the shard leaves,
/// the lease expires, or this member is durably terminated, and every such
/// claim advances the operation fence. A shard lost and regained between two
/// samples therefore keeps its effect: the operation lease, not a pinned
/// revision, is what excludes another member here. Discovery, cursors and
/// acquisition still require the exact revision they scanned.
// formal: blocked — Read the original routing snapshot and forward scope and expiry. | DispatchRouting and clock | cma_sandbox_ops::worker::receiver_placement::held_deadline | running_effect_outlives_a_new_revision_that_keeps_its_shard
pub(super) fn held_placement(
    routing: &DispatchRouting,
    candidate: &ScopedCandidate<SandboxId>,
    member: &str,
) -> Option<Instant> {
    let view = routing.snapshot(Instant::now())?;
    held_deadline(view.work_scope(), candidate, member, view.valid_until())
}
