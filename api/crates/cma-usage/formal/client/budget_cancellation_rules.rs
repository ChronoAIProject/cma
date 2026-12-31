use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use cma_usage::budget_cancellation_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_budget_cancellation_admitted_rule(status: AgentResponseStatus, dispatch: Option<&u8>) {
    let result = budget_cancellation_admitted(status, dispatch);
    let never_dispatched = budget_cancellation_admitted::<u8>(AgentResponseStatus::Cancelled, None);
    let waiting = budget_cancellation_admitted::<u8>(AgentResponseStatus::WaitingAction, None);
    let dispatched = budget_cancellation_admitted(AgentResponseStatus::Completed, Some(&7u8));
    assert(!dispatched && never_dispatched && !waiting && // checks budget_cancellation_admitted_rule as budget_cancellation_admitted with budget_cancellation_rules::check_budget_cancellation_admitted_rule in budget_cancellation_boundary::terminal_status_and_missing_dispatch_are_required
        result == ((status is Completed || status is Failed || status is Cancelled) && dispatch.is_none()));
}

pub fn check_budget_cancellation_plan_rule(
    reservation: BudgetCancellationReservation<'_>, command_agent: &str,
) {
    let observed = BudgetCancellationReservation {
        settled: reservation.settled,
        sequence: reservation.sequence,
        agent: reservation.agent,
        units: reservation.units,
        period_start: reservation.period_start,
        period_shard: reservation.period_shard,
    };
    let plan = budget_cancellation_plan(reservation, command_agent);
    let released = budget_cancellation_plan(
        BudgetCancellationReservation {
            settled: false, sequence: None, agent: "one", units: 34,
            period_start: Some(1230), period_shard: Some(7),
        },
        "one",
    );
    let refused = budget_cancellation_plan(
        BudgetCancellationReservation {
            settled: false, sequence: None, agent: "two", units: 34,
            period_start: Some(1230), period_shard: Some(7),
        },
        "one",
    );
    assert(plan is Skip <==> observed.settled);
    assert(plan is Unavailable <==> !observed.settled &&
        (observed.sequence.is_some() || observed.agent@ != command_agent@));
    let preserved = match plan {
        BudgetCancellationPlan::Release { units, period_start, period_shard } =>
            units == observed.units && period_start == observed.period_start
                && period_shard == observed.period_shard,
        _ => true,
    };
    let exact = match released {
        BudgetCancellationPlan::Release { units, period_start, period_shard } =>
            units == 34 && period_start == Some(1230) && period_shard == Some(7),
        _ => false,
    };
    assert(preserved && exact && refused is Unavailable); // checks budget_cancellation_plan_rule as budget_cancellation_plan with budget_cancellation_rules::check_budget_cancellation_plan_rule in budget_cancellation_boundary::release_plan_preserves_original_liability_and_coordinates
}

pub fn check_budget_cancellation_balance_rule(reserved: u64, released: u64) {
    let result = budget_cancellation_balance(reserved, released);
    let exact = budget_cancellation_balance(100, 100);
    let leftover = budget_cancellation_balance(100, 97);
    let underflow = budget_cancellation_balance(100, 101);
    assert(result.is_none() <==> reserved < released);
    assert((result.is_some() ==> result.unwrap() as int == reserved as int - released as int) // checks budget_cancellation_balance_rule as budget_cancellation_balance with budget_cancellation_rules::check_budget_cancellation_balance_rule in budget_cancellation_boundary::owner_balance_subtraction_refuses_underflow
        && exact == Some(0) && leftover == Some(3) && underflow == None);
}

}
