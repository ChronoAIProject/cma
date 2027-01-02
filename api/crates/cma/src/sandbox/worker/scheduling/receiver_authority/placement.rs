//! Placement authority for the running effects of a claimed Sandbox operation.

use std::future::Future;

use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::SandboxId;
use tokio::sync::watch;
use tokio::time::Instant;

use super::{while_placed, ReceiverScope};
use crate::agent_manager::shard_router::DispatchRouting;
use cma_operation_runner::fenced_timeout::receiver_authority_rules::scope_assigns_shard;

impl ReceiverScope {
    pub(super) fn placement_deadline(&self) -> Option<Instant> {
        held_placement(
            &self.routing,
            &self.candidate,
            &self.claim.lease.owner_member,
        )
    }

    pub(super) fn holds_shard(&self, scope: &WorkScope<'_>) -> bool {
        assigns_shard(scope, &self.candidate, &self.claim.lease.owner_member)
    }

    pub(super) fn placement_ended(&self, current_revision: u64) {
        let view = self.routing.snapshot(Instant::now());
        let reason = match view.as_ref().and_then(|view| view.work_scope()) {
            None => "placement expired or withdrawn",
            Some(scope) if !self.holds_shard(&scope) => "shard left the lease member",
            Some(_) => "placement deadline passed or its watch closed",
        };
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
pub(super) fn held_placement(
    routing: &DispatchRouting,
    candidate: &ScopedCandidate<SandboxId>,
    member: &str,
) -> Option<Instant> {
    let view = routing.snapshot(Instant::now())?;
    view.work_scope()
        .filter(|scope| assigns_shard(scope, candidate, member))?;
    Some(view.valid_until())
}

// formal: blocked — Check the current assignment for the exact lease member and canonical Sandbox shard. | Layer 2 shard key and Runner rule | Project the observed member, candidate shard and canonical Sandbox shard into the proved Runner comparison. | sandbox::worker::scheduling::receiver_authority::tests::renewal_reads_only_the_three_live_grants_and_cached_proof_still_checks_custody
fn assigns_shard(
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<SandboxId>,
    member: &str,
) -> bool {
    scope_assigns_shard(
        scope,
        member,
        candidate.shard_id,
        layer2_core::sandbox_shard_id(candidate.sandbox_id.as_str()),
    )
}

/// Run `effect` while `placement` holds, checking it again at every placement
/// revision. `None` means the placement ended before `effect` completed.
pub(super) async fn while_held<F: Future>(
    revisions: &mut watch::Receiver<u64>,
    placement: impl Fn() -> Option<Instant>,
    effect: F,
) -> Option<F::Output> {
    let placed = while_placed(&placement, effect);
    tokio::pin!(placed);
    loop {
        tokio::select! {
            biased;
            output = &mut placed => return output,
            changed = revisions.changed() => {
                if changed.is_err() || placement().is_none() {
                    return None;
                }
            }
        }
    }
}
