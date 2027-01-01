//! Observe the current routing snapshot for a running Sandbox receiver.

use cma_operation_runner::receiver::{displaced_claim_action, DisplacedClaimAction};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::SandboxId;
use tokio::time::Instant;

use super::receiver_acquisition_rules::{receiver_candidate_scoped, receiver_grant_in_scope};
use super::receiver_placement::{held_deadline, loss_reason};

// formal: blocked — Read the live placement once and return its original deadline for the exact shard and lease holder. | routing snapshot and Tokio Instant | held_deadline, running_placement_holds | receiver_placement::receiver_placement_observes_the_original_scope
pub fn observe_held_placement<View>(
    snapshot: impl FnOnce(Instant) -> Option<View>,
    scope: impl for<'a> FnOnce(&'a View) -> Option<WorkScope<'a>>,
    deadline: impl FnOnce(&View) -> Instant,
    candidate: &ScopedCandidate<SandboxId>,
    member: &str,
) -> Option<Instant> {
    let view = snapshot(Instant::now())?;
    held_deadline(scope(&view), candidate, member, deadline(&view))
}

// formal: blocked — Read the live placement once and select the existing refusal diagnostic. | routing snapshot and Tokio Instant | loss_reason, placement_loss_reason | receiver_placement::receiver_placement_observes_the_original_scope
pub fn observe_placement_loss<View>(
    snapshot: impl FnOnce(Instant) -> Option<View>,
    scope: impl for<'a> FnOnce(&'a View) -> Option<WorkScope<'a>>,
    candidate: &ScopedCandidate<SandboxId>,
    member: &str,
) -> &'static str {
    let view = snapshot(Instant::now());
    loss_reason(view.as_ref().and_then(scope), candidate, member)
}

// formal: blocked — Read the replacement scope only after the original placement is lost. | routing snapshots and Tokio Instant | displaced_claim_action | receiver_placement::displacement_rechecks_the_live_scope_before_releasing
pub fn observe_displaced_claim<View>(
    still_placed: impl FnOnce() -> bool,
    snapshot: impl FnOnce(Instant) -> Option<View>,
    scope: impl for<'a> FnOnce(&'a View) -> Option<WorkScope<'a>>,
    member: &str,
    shard: u16,
    kind: MajorOpKind,
) -> DisplacedClaimAction {
    if still_placed() {
        return DisplacedClaimAction::Ignore;
    }
    let view = snapshot(Instant::now());
    let scope = view.as_ref().and_then(scope);
    displaced_claim_action(scope.as_ref(), member, shard, kind)
}

// formal: core — Project the candidate and its canonical Sandbox shard for the admission rule. | worker::receiver_acquisition_rules::receiver_candidate_scoped
pub fn receiver_candidate_in_scope(
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<SandboxId>,
) -> bool {
    receiver_candidate_scoped(
        scope,
        candidate.id.as_str(),
        candidate.sandbox_id.as_str(),
        candidate.placement_revision,
        candidate.shard_id,
        layer2_core::sandbox_shard_id(candidate.sandbox_id.as_str()),
    )
}

// formal: core — Read the actual Sandbox shard for a present scope and qualify its pinned receiver grant. | receiver_grant_in_scope
pub fn receiver_grant_placement_matches(
    observed: Option<WorkScope<'_>>,
    admitted: &WorkScope<'_>,
    candidate: &ScopedCandidate<SandboxId>,
) -> bool {
    observed.is_some_and(|observed| {
        receiver_grant_in_scope(
            &observed,
            admitted.placement_revision,
            candidate.placement_revision,
            candidate.shard_id,
            layer2_core::sandbox_shard_id(candidate.sandbox_id.as_str()),
        )
    })
}

// formal: blocked — Carry the original routing deadline only from an exact grant placement. | live routing snapshot and Tokio Instant | receiver_grant_in_scope | receiver_incarnation::grant_deadline_reads_the_exact_placed_snapshot
pub fn observe_receiver_grant_placement<View>(
    sampled_at: Instant,
    snapshot: impl FnOnce(Instant) -> Option<View>,
    scope: impl for<'a> FnOnce(&'a View) -> Option<WorkScope<'a>>,
    deadline: impl FnOnce(&View) -> Instant,
    admitted: &WorkScope<'_>,
    candidate: &ScopedCandidate<SandboxId>,
) -> Option<Instant> {
    let view = snapshot(sampled_at)?;
    receiver_grant_placement_matches(scope(&view), admitted, candidate).then(|| deadline(&view))
}
