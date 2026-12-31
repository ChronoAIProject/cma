//! What an accepted runtime output changes besides its checkpoint.

use crate::delivery_evidence::DeliveryStage;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("output_commit_spec.rs");

/// What a runtime sends while a fresh process loads a retained conversation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartUpdate {
    /// A receipt without an effect, or runtime metadata.
    Bookkeeping,
    /// Owner text, thoughts, plans, usage and session settings.
    History,
    /// Agent text or a tool call without evidence of a prompt.
    UnpromptedOutput,
    /// Anything that belongs to a live turn.
    LiveOutput,
}

/// What a restart does with an update.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartEffect {
    Keep,
    /// Commit only the receipt.
    ReceiptOnly,
    Refuse,
}

// Rule — A restart keeps bookkeeping, records only the receipt of retained history and refuses the output of a live turn.
#[cfg_attr(verus_keep_ghost, verus_spec(effect =>
    ensures restart_effect_rule(update, effect),
))]
pub fn restart_effect(update: RestartUpdate) -> RestartEffect {
    match update {
        RestartUpdate::Bookkeeping => RestartEffect::Keep,
        RestartUpdate::History | RestartUpdate::UnpromptedOutput => RestartEffect::ReceiptOnly,
        RestartUpdate::LiveOutput => RestartEffect::Refuse,
    }
}

// Rule — Live readers hear of a commit that added rows to the log or closed the turn.
#[cfg_attr(verus_keep_ghost, verus_spec(publishes =>
    ensures published_head_rule(appended, turn_closed, publishes),
))]
pub fn publishes_head(appended: usize, turn_closed: bool) -> bool {
    appended > 0 || turn_closed
}

// Rule — A finished prompt may retire its queued message when its operation ran in this turn, the turn completes now and a delivered message is still held.
#[cfg_attr(verus_keep_ghost, verus_spec(finished =>
    ensures finished_prompt_rule(turn, operation_turn, stage, completes, delivered, finished),
))]
pub fn prompt_is_finished(
    turn: u64,
    operation_turn: u64,
    stage: DeliveryStage,
    completes: bool,
    delivered: bool,
) -> bool {
    operation_turn == turn && matches!(stage, DeliveryStage::Observed) && completes && delivered
}

// Rule — The start row of the turn proves its origin only when it belongs to the Agent, has the number of the turn and was written with the dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(proves =>
    ensures prompt_origin_rule(same_agent, row, named, turn, same_time, proves),
))]
pub fn proves_prompt_origin(
    same_agent: bool,
    row: u64,
    named: u64,
    turn: u64,
    same_time: bool,
) -> bool {
    same_agent && row == turn && named == turn && same_time
}

// Rule — Only the delivered message that the turn names, with the payload and the dispatch time of the operation, leaves the queue.
#[cfg_attr(verus_keep_ghost, verus_spec(retires =>
    ensures retired_message_rule(message, origin, delivered, same_payload, same_dispatch, retires),
))]
pub fn retires_queued_message(
    message: u64,
    origin: u64,
    delivered: bool,
    same_payload: bool,
    same_dispatch: bool,
) -> bool {
    message == origin && delivered && same_payload && same_dispatch
}
