verus! {

pub open spec fn credit_interrupt_admission(
    command: InterruptCommand<'_>,
    reservation: InterruptReservation<'_>,
    policy: InterruptPolicy<'_>,
    accepted: bool,
) -> bool {
    accepted <==> {
        &&& command.id@ == reservation.command@
        &&& command.agent@ == reservation.agent@
        &&& command.turn == Some(reservation.turn)
        &&& crate::rules::personal_custody(reservation.payer, command.owner, true)
        &&& crate::rules::personal_custody(reservation.payer, policy.owner, true)
        &&& policy.revision == reservation.policy_revision
    }
}

pub open spec fn credit_interrupt_queue_window(
    now: Option<u64>,
    deadline: Option<u64>,
    live: bool,
) -> bool {
    match (now, deadline) {
        (Some(observed), Some(original)) => live <==> observed < original,
        _ => !live,
    }
}

pub open spec fn credit_preflight_permission(
    caller: &SubjectId,
    owner: &SubjectId,
    control_any: bool,
    use_own: bool,
    allowed: bool,
) -> bool {
    allowed <==> (control_any || (caller.0@ == owner.0@ && use_own))
}

pub open spec fn credit_interrupt_execution(
    command: InterruptCommand<'_>,
    reservation: InterruptReservation<'_>,
    policy: InterruptPolicy<'_>,
    sandbox: (CreditPauseCoordinates<'_>, CreditPauseSnapshot<'_>),
    agent: (CreditInterruptCoordinates<'_>, CreditInterruptSnapshot<'_>),
    allowed: bool,
) -> bool {
    allowed <==> (
        credit_interrupt_admission(command, reservation, policy, true)
        && cma_sandbox_domain::owner_pause::credit_pause_target_rule(sandbox.0, Some(sandbox.1), true)
        && cma_sandbox_domain::owner_pause::credit_interrupt_target_rule(agent.0, agent.1, true)
    )
}

}
