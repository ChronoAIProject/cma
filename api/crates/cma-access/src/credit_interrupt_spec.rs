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

}
