//! Select checkpoint evidence from the captured recovery anchor.

use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_source_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures recovery_checkpoint_source_rule(status_change, required)))]
pub fn recovery_checkpoint_required(status_change: Option<AgentStatus>) -> bool {
    matches!(status_change, Some(AgentStatus::Failed))
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_checkpoint_turn_rule(turn, first_append, valid)))]
pub fn recovery_checkpoint_turn_precedes(turn: u64, first_append: u64) -> bool {
    turn != 0 && turn < first_append
}

// Rule — A checkpoint proves a failure only when it recorded the anchor, belongs to the Agent and began after the failed turn. Each one is asked only after the one before it holds.
#[cfg_attr(verus_keep_ghost, verus_spec(proved =>
    requires matches_agent.requires(()), !(matches_agent.ensures((), true) && matches_agent.ensures((), false)),
    ensures recovery_checkpoint_proved_rule(recorded, matches_agent, turn, first_append, proved),
))]
pub fn recovery_checkpoint_proved<F: FnOnce() -> bool>(
    recorded: bool,
    matches_agent: F,
    turn: u64,
    first_append: u64,
) -> bool {
    recorded && matches_agent() && recovery_checkpoint_turn_precedes(turn, first_append)
}
