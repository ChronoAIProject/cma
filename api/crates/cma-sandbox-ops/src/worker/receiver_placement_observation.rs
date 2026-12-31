//! Observe the current routing snapshot for a running Sandbox receiver.

use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::SandboxId;
use tokio::time::Instant;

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
