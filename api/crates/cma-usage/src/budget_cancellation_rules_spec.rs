verus! {

pub open spec fn budget_cancellation_admitted_rule<T>(
    status: AgentResponseStatus, dispatch: Option<&T>, admitted: bool,
) -> bool {
    admitted == ((status is Completed || status is Failed || status is Cancelled) && dispatch.is_none())
}

pub open spec fn budget_cancellation_plan_rule(
    reservation: BudgetCancellationReservation<'_>, command_agent: &str, plan: BudgetCancellationPlan,
) -> bool {
    match plan {
        BudgetCancellationPlan::Skip => reservation.settled,
        BudgetCancellationPlan::Unavailable => !reservation.settled
            && (reservation.sequence.is_some() || reservation.agent@ != command_agent@),
        BudgetCancellationPlan::Release { units, period_start, period_shard } =>
            !reservation.settled && reservation.sequence.is_none()
                && reservation.agent@ == command_agent@
                && units == reservation.units && period_start == reservation.period_start
                && period_shard == reservation.period_shard,
    }
}

pub open spec fn budget_cancellation_balance_rule(
    reserved: u64, released: u64, remainder: Option<u64>,
) -> bool {
    match remainder {
        None => reserved < released,
        Some(balance) => reserved >= released && balance as int == reserved as int - released as int,
    }
}

}
