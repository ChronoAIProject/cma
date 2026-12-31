//! Release only reservations for commands that could not dispatch.

use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_cancellation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures budget_cancellation_admitted_rule(status, dispatch, admitted)
))]
pub fn budget_cancellation_admitted<T>(status: AgentResponseStatus, dispatch: Option<&T>) -> bool {
    status.is_terminal() && dispatch.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BudgetCancellationReservation<'a> {
    pub settled: bool,
    pub sequence: Option<u64>,
    pub agent: &'a str,
    pub units: u64,
    pub period_start: Option<u64>,
    pub period_shard: Option<u16>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BudgetCancellationPlan {
    Skip,
    Unavailable,
    Release {
        units: u64,
        period_start: Option<u64>,
        period_shard: Option<u16>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures budget_cancellation_plan_rule(reservation, command_agent, plan)
))]
pub fn budget_cancellation_plan(
    reservation: BudgetCancellationReservation<'_>,
    command_agent: &str,
) -> BudgetCancellationPlan {
    if reservation.settled {
        BudgetCancellationPlan::Skip
    } else if reservation.sequence.is_some() || reservation.agent != command_agent {
        BudgetCancellationPlan::Unavailable
    } else {
        BudgetCancellationPlan::Release {
            units: reservation.units,
            period_start: reservation.period_start,
            period_shard: reservation.period_shard,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(remainder =>
    ensures budget_cancellation_balance_rule(reserved, released, remainder)
))]
pub fn budget_cancellation_balance(reserved: u64, released: u64) -> Option<u64> {
    reserved.checked_sub(released)
}
