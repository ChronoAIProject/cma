verus! {

pub open spec fn startup_proof_rule(
    ended: EndedReceiver, reserved: Option<i64>, cause: RollbackCause, refusal: Option<ProofRefusal>,
) -> bool {
    match ended {
        EndedReceiver::Purged { fence: None } => refusal == Some(ProofRefusal::NotAnAgentSlot),
        EndedReceiver::Purged { fence: Some(fence) } => {
            let own = if fence <= i64::MAX { reserved == Some(fence as i64) } else { reserved is None };
            refusal == if own { None } else { Some(ProofRefusal::OtherReservation) }
        },
        EndedReceiver::Checkout { on_purge } => {
            refusal == if on_purge || cause is EffectRefused { None } else { Some(ProofRefusal::OtherCause) }
        },
    }
}

#[verifier::prophetic]
pub open spec fn startup_evidence_rule<D, M, F: FnOnce(&D) -> bool, G: FnOnce(&M) -> bool>(
    ended: EndedReceiver, stored: StoredEvidence<'_, D, M>, same_reservation: F, same_checkout: G,
    bound: Option<BoundEvidence>,
) -> bool {
    let at_open = ended matches EndedReceiver::Checkout { on_purge } && !on_purge;
    match bound {
        Some(BoundEvidence::Checkout) => at_open && stored.reservation is Absent
            && (stored.checkout matches Some(held) && same_checkout.ensures((held,), true)),
        Some(evidence) => !at_open && (evidence is Reservation <==> ended is Purged) && stored.checkout is None
            && (stored.reservation matches StoredReservation::Held(held) && same_reservation.ensures((held,), true)),
        None => if at_open {
            !(stored.reservation is Absent) || stored.checkout is None
                || (stored.checkout matches Some(held) && same_checkout.ensures((held,), false))
        } else {
            stored.checkout is Some || !(stored.reservation is Held)
                || (stored.reservation matches StoredReservation::Held(held) && same_reservation.ensures((held,), false))
        },
    }
}

#[verifier::prophetic]
pub open spec fn startup_refused_open_rule<M, F: FnOnce(&M) -> bool>(
    open: &RefusedOpen<'_, M>, request: &str, same: F, fits: bool,
) -> bool {
    let untouched = {
        &&& (open.request matches Some(stored) && stored@ == request@)
        &&& !open.skill_refused
        &&& open.debts == 0 && open.receipts == 0
        &&& open.ready_at is None && open.conversation is None && open.generation is None
    };
    if fits {
        untouched && (open.checkout matches Some(held) && same.ensures((held,), true))
    } else {
        !untouched || open.checkout is None || (open.checkout matches Some(held) && same.ensures((held,), false))
    }
}

pub open spec fn startup_command_waits_rule(ended: EndedReceiver, origin: StartOrigin, waits: bool) -> bool {
    waits == (ended is Checkout && (origin is Manual || origin is WorkspaceProfile))
}

#[verifier::prophetic]
pub open spec fn startup_command_rule<R, F: FnOnce(&R, &R) -> bool>(
    stored: FirstCommand<'_, R>, pending: bool, claimed: FirstCommand<'_, R>, waits: bool, same: F, unchanged: bool,
) -> bool {
    let hold = match (stored.hold, claimed.hold) {
        (Some(stored), Some(claimed)) => stored@ == claimed@,
        (stored, claimed) => stored is None && claimed is None,
    };
    let queued = waits ==> pending;
    match (stored.receipt, claimed.receipt) {
        (Some(stored), Some(claimed)) => if unchanged {
            hold && queued && same.ensures((stored, claimed), true)
        } else {
            !(hold && queued) || same.ensures((stored, claimed), false)
        },
        (stored, claimed) => unchanged == (stored is None && claimed is None && hold),
    }
}

pub open spec fn startup_command_end_rule<R>(claimed: FirstCommand<'_, R>, waits: bool, end: CommandEnd<'_, R>) -> bool {
    match claimed.receipt {
        Some(command) => end == if waits { CommandEnd::Nothing } else { CommandEnd::Fail(command) },
        None => end == if claimed.hold is Some { CommandEnd::HoldWithoutCommand } else { CommandEnd::Nothing },
    }
}

} // verus!
