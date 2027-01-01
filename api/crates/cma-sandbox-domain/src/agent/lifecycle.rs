//! Decide how a stop, an interruption and a process close change an Agent.

use crate::agent_operation_delivery::{
    permits_operation_delivery, AgentOperationDelivery, OperationDeliveryAction,
};
use crate::agent_skill_status::AgentSkillInstallStatus;
use crate::agent_work::{agent_open_effect, AgentCleanupDebt, AgentWorkReceipt};
use crate::first_message::delivery::delivery_ended;
use crate::first_message_shape::FirstMessageDelivery;
use crate::queued_message::{QueuedAgentMessage, QueuedMessageState};
use crate::status::AgentStatus;
use crate::store::AgentStopReason;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_spec.rs");

// Rule — Only a live Agent accepts a stop request, and only while no stop is requested or recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_request_rule(status, requested, recorded, result)))]
pub fn stop_request_admitted(
    status: AgentStatus,
    requested: Option<&AgentStopReason>,
    recorded: Option<&AgentStopReason>,
) -> Result<(), SandboxModelError> {
    if !status.is_live() || requested.is_some() || recorded.is_some() {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.requested_stop_reason",
        });
    }
    Ok(())
}

// Rule — A stopping Agent fails its last skill while that installation is still unconfirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(fails => ensures stopped_skill_rule(status, last, fails)))]
pub fn stop_fails_skill(status: AgentStatus, last: Option<AgentSkillInstallStatus>) -> bool {
    matches!(status, AgentStatus::Stopping)
        && matches!(last, Some(AgentSkillInstallStatus::Pending))
}

/// The turn that stays active and the turn that an interruption ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnSettlement {
    pub active: Option<u64>,
    pub ended: Option<u64>,
}

// Rule — An interruption ends the active turn, so a second one finds none.
#[cfg_attr(verus_keep_ghost, verus_spec(settlement => ensures ended_turn_rule(active, settlement)))]
pub fn interrupted_turn(active: Option<u64>) -> TurnSettlement {
    TurnSettlement {
        active: None,
        ended: active,
    }
}

// Rule — A close names the one operation that opened the process. No open operation or more than one is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_process_rule(receipts@, debts@, result)))]
pub fn open_process_operation<'a>(
    receipts: &'a [AgentWorkReceipt],
    debts: &'a [AgentCleanupDebt],
) -> Result<&'a str, SandboxModelError> {
    let mut found: Option<&'a str> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= receipts.len(),
            only_open_effect(receipts@, debts@, index as int, found),
        decreases receipts.len() - index,
    ))]
    while index < receipts.len() {
        if agent_open_effect(receipts[index].effect) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(open_effect_at(receipts@, debts@, index as int)); }
            if found.is_some() {
                return Err(SandboxModelError::InvalidValue {
                    field: "agent.work.open_process",
                });
            }
            found = Some(receipts[index].operation_id.as_str());
        }
        index += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= debts.len(),
            only_open_effect(receipts@, debts@, receipts.len() + index as int, found),
        decreases debts.len() - index,
    ))]
    while index < debts.len() {
        if agent_open_effect(debts[index].effect) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(open_effect_at(receipts@, debts@, receipts.len() + index as int)); }
            if found.is_some() {
                return Err(SandboxModelError::InvalidValue {
                    field: "agent.work.open_process",
                });
            }
            found = Some(debts[index].operation_id.as_str());
        }
        index += 1;
    }
    match found {
        Some(operation) => Ok(operation),
        None => Err(SandboxModelError::InvalidValue {
            field: "agent.work.open_process",
        }),
    }
}

// Rule — A stored counter is left out only while it is zero.
#[cfg_attr(verus_keep_ghost, verus_spec(unset => ensures unset_counter_rule(*counter, unset)))]
pub fn counter_unset(counter: &u64) -> bool {
    *counter == 0
}

// Rule — A stored flag is left out only while it is not set.
#[cfg_attr(verus_keep_ghost, verus_spec(unset => ensures unset_flag_rule(*flag, unset)))]
pub fn flag_unset(flag: &bool) -> bool {
    !*flag
}

// Rule — An Agent is idle when it is ready with settled work, no stop, no turn, only delivered messages, an ended first message and no operation that holds the dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(idle =>
    ensures idle_agent_rule(status, settled, stop, active_turn, queued@, first_message, operation, idle),
))]
pub fn agent_is_idle(
    status: AgentStatus,
    settled: bool,
    stop: Option<&AgentStopReason>,
    active_turn: Option<u64>,
    queued: &[QueuedAgentMessage],
    first_message: Option<FirstMessageDelivery>,
    operation: Option<AgentOperationDelivery>,
) -> bool {
    if !matches!(status, AgentStatus::Ready) || !settled || stop.is_some() || active_turn.is_some()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= queued@.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] queued@[i]).state is Delivered,
        decreases queued@.len() - index,
    ))]
    while index < queued.len() {
        if !matches!(queued[index].state, QueuedMessageState::Delivered) {
            return false;
        }
        index += 1;
    }
    let first_message_ended = match first_message {
        Some(state) => delivery_ended(state),
        None => true,
    };
    let dispatch_held = match operation {
        Some(state) => permits_operation_delivery(state, OperationDeliveryAction::HoldDispatch),
        None => false,
    };
    first_message_ended && !dispatch_held
}
