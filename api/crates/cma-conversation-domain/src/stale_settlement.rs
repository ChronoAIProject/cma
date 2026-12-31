//! When a turn without progress may be ended from the seal of its producer.

use crate::delivery_evidence::DeliveryStage;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stale_settlement_spec.rs");

/// Every condition of a turn that its producer may still settle.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaleTurn {
    /// The Agent works, has no stop, cleanup, lease or pending skill.
    pub agent_working: bool,
    /// The producer owns this Agent with the current protocol.
    pub owned: bool,
    /// The Sandbox is active and is the Agent's own one.
    pub parent_active: bool,
    /// The command is an open message of this Agent and its owner.
    pub open_message: bool,
    /// The dispatch names this command, turn and generation.
    pub same_dispatch: bool,
    /// The delivery of the message can still be settled.
    pub probe: bool,
    /// Another operation blocks the turn.
    pub blocked: bool,
    /// The checkpoint is current, and unfinished text has a durable output.
    pub checkpoint: bool,
}

// Rule — A seal may settle a message that has arrived, or one that is only fenced while the Agent still holds that same message operation.
#[cfg_attr(verus_keep_ghost, verus_spec(allows =>
    ensures settleable_delivery_rule(stage, held, allows),
))]
pub fn delivery_is_settleable(stage: DeliveryStage, held: Option<DeliveryStage>) -> bool {
    match stage {
        DeliveryStage::Written | DeliveryStage::Observed => true,
        DeliveryStage::Fenced => matches!(
            held,
            Some(DeliveryStage::Fenced | DeliveryStage::Written | DeliveryStage::Observed)
        ),
        DeliveryStage::NotWritten | DeliveryStage::Uncertain | DeliveryStage::RuntimeLost => false,
    }
}

// Rule — A turn without progress can be settled while every record still names it and nothing else holds the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(settleable =>
    ensures stale_turn_rule(turn, settleable),
))]
pub fn stale_turn_is_settleable(turn: StaleTurn) -> bool {
    turn.agent_working
        && turn.owned
        && turn.parent_active
        && turn.open_message
        && turn.same_dispatch
        && turn.probe
        && !turn.blocked
        && turn.checkpoint
}

// Rule — A seal proves that the message was never written only without a stop and without text, while the message still waits for its write.
#[cfg_attr(verus_keep_ghost, verus_spec(unwritten =>
    ensures unwritten_seal_rule(refused, stopped, empty, waiting, unwritten),
))]
pub fn seal_proves_unwritten(refused: bool, stopped: bool, empty: bool, waiting: bool) -> bool {
    refused && !stopped && empty && waiting
}

// Rule — A seal is accepted when it matches this turn or proves the missing write, agrees with the durable output, covers unfinished text and has a readable time.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures accepted_seal_rule(unwritten, matches_turn, same_output, empty, covers, dated, accepted),
))]
pub fn accepts_turn_seal(
    unwritten: bool,
    matches_turn: bool,
    same_output: bool,
    empty: bool,
    covers: bool,
    dated: bool,
) -> bool {
    (unwritten || matches_turn) && same_output && (empty || covers) && dated
}

// Rule — The end of a turn proves that its prompt ran only when the prompt was written and is still the open operation of the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(proves =>
    ensures sealed_prompt_rule(unwritten, held, dispatched, proves),
))]
pub fn seal_proves_prompt(unwritten: bool, held: Option<(u64, bool)>, dispatched: u64) -> bool {
    match held {
        Some((sequence, fenced)) => !unwritten && sequence == dispatched && fenced,
        None => false,
    }
}
