//! What a conversation change is for, read from its proofs and its log rows.

use crate::capacity_settlement::CapacitySettlement;
use crate::delivery_evidence::DeliveryStage;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mutation_purpose_spec.rs");

/// The one log row of a change that reports the delivery of an operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoggedDelivery {
    pub operation: u64,
    pub interrupt: bool,
    pub stage: DeliveryStage,
}

/// Agent output that a full log kept from the public history.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldOutput {
    pub current: bool,
    pub empty: bool,
}

// Rule — A change answers an approval only under the parent authority of a caller. The runtime's own record of an answer has none.
#[cfg_attr(verus_keep_ghost, verus_spec(answers =>
    ensures approval_mutation_rule(guarded, resolves, answers),
))]
pub fn mutation_answers_approval(guarded: bool, resolves: bool) -> bool {
    guarded && resolves
}

// Rule — A change admits a context refresh when it has parent authority and its refresh was not sent yet.
#[cfg_attr(verus_keep_ghost, verus_spec(admits =>
    ensures context_mutation_rule(guarded, refresh, stage, admits),
))]
pub fn mutation_admits_context(guarded: bool, refresh: bool, stage: DeliveryStage) -> bool {
    guarded && refresh && matches!(stage, DeliveryStage::Fenced)
}

// Rule — A change retires an ended interrupt when its only log row reports that the runtime of this same interrupt is lost.
#[cfg_attr(verus_keep_ghost, verus_spec(retires =>
    ensures retired_interrupt_rule(ended, operation, logged, retires),
))]
pub fn mutation_retires_interrupt(
    ended: bool,
    operation: u64,
    logged: Option<LoggedDelivery>,
) -> bool {
    match logged {
        Some(row) => {
            ended
                && row.interrupt
                && row.operation == operation
                && matches!(row.stage, DeliveryStage::RuntimeLost)
        }
        None => false,
    }
}

// Rule — While an expired deadline blocks a turn, a change may neither add input nor change that deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(refuses =>
    ensures deadline_refusal_rule(blocks, input, changed, refuses),
))]
pub fn deadline_refuses_mutation(blocks: bool, input: bool, changed: bool) -> bool {
    blocks && (input || changed)
}

// Rule — A change touches the work of an Agent only to install a skill. An installation needs an active Sandbox and exactly its own log row.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures work_change_rule(changed, installs, active, logged, valid),
))]
pub fn valid_work_change(changed: bool, installs: bool, active: bool, logged: bool) -> bool {
    if installs {
        active && logged
    } else {
        !changed
    }
}

// Rule — A change needs admission when it installs a skill, renames the Agent or adds input.
#[cfg_attr(verus_keep_ghost, verus_spec(needed =>
    ensures admission_need_rule(installs, renames, input, needed),
))]
pub fn mutation_needs_admission(installs: bool, renames: bool, input: bool) -> bool {
    installs || renames || input
}

// Rule — Held output is kept privately when the final rows had no room for it.
#[cfg_attr(verus_keep_ghost, verus_spec(keeps =>
    ensures private_output_rule(settlement, output, keeps),
))]
pub fn keeps_private_output(settlement: CapacitySettlement, output: bool) -> bool {
    output && matches!(settlement, CapacitySettlement::Private)
}

// Rule — A full log may end a turn when the held output is absent, empty or from the current state of the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(settles =>
    ensures held_output_rule(held, settles),
))]
pub fn held_output_may_settle(held: Option<HeldOutput>) -> bool {
    match held {
        Some(held) => held.current || held.empty,
        None => true,
    }
}

// Rule — The last row of a settled turn leads from the current status to ready.
#[cfg_attr(verus_keep_ghost, verus_spec(exact =>
    ensures settled_status_rule(from_current, to_ready, exact),
))]
pub fn settled_status_is_exact(from_current: bool, to_ready: bool) -> bool {
    from_current && to_ready
}

// Rule — A repeated interruption returns its message only when that message follows the control under the same key and for the same Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures replayed_message_rule(follows, same_key, same_agent, same),
))]
pub fn replayed_message_is_same(follows: bool, same_key: bool, same_agent: bool) -> bool {
    follows && same_key && same_agent
}
