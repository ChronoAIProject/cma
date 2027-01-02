// The exact choices for the claim, the reservation and the reconciliation of a command.

verus! {

#[verifier::prophetic]
pub open spec fn interrupt_claim_rule<E, F: FnOnce() -> Result<bool, E>>(
    same_command: bool,
    interrupt: bool,
    expired: bool,
    claim: F,
    claimed: Result<bool, E>,
) -> bool {
    if same_command && interrupt && !expired {
        claim.ensures((), claimed)
    } else {
        claimed == Ok::<bool, E>(false)
    }
}

pub open spec fn launch_reservation_rule(reservation: LaunchReservation, admitted: bool) -> bool {
    let running_interrupt = reservation.control_guard && reservation.interrupt
        && !reservation.queued_target && reservation.replacement is None;
    let authorized = if reservation.launch_guard {
        reservation.requested && !running_interrupt
    } else {
        reservation.requested ==> running_interrupt
    };
    admitted <==> authorized && reservation.replacement != Some(true)
}

#[verifier::prophetic]
pub open spec fn reconciliation_unchanged_rule<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    dispatched: bool,
    ended: bool,
    parked: F,
    unchecked: G,
    unchanged: bool,
) -> bool {
    if !dispatched || ended {
        unchanged
    } else if unchanged {
        parked.ensures((), true) && unchecked.ensures((), false)
    } else {
        parked.ensures((), false) || unchecked.ensures((), true)
    }
}

// A question about the park has one answer.
#[verifier::prophetic]
pub open spec fn single_park_answer<F: FnOnce() -> bool>(answer: F) -> bool {
    !(answer.ensures((), true) && answer.ensures((), false))
}

pub open spec fn plain_interrupt_target_rule(
    kind: AgentOperationKind, source: AgentSourceKind, person_owned: bool,
    turn: Option<u64>, generation: Option<u64>, target: Option<(u64, u64)>,
) -> bool {
    if kind is Interrupt && person_owned && (source is UserInterface || source is Api)
        && turn.is_some() && generation.is_some()
        && turn.unwrap() > 0 && generation.unwrap() > 0 {
        target == Some((turn.unwrap(), generation.unwrap()))
    } else {
        target.is_none()
    }
}

pub open spec fn plain_interrupt_response_rule<Id>(
    target: (u64, u64), source_kind: AgentOperationKind, status: AgentResponseStatus,
    guild_launch: bool, response_id: Option<Id>, dispatch: Option<(u64, u64)>, bound: Option<Id>,
) -> bool {
    if source_kind is SendMessage && (status is Queued || status is InProgress || status is WaitingAction)
        && !guild_launch && dispatch == Some(target) {
        bound == response_id
    } else {
        bound.is_none()
    }
}

pub open spec fn interrupt_generation_rule(
    retained: Option<u64>, current: Option<u64>, matches: bool,
) -> bool {
    matches <==> retained.is_none() || retained == current
}

}
