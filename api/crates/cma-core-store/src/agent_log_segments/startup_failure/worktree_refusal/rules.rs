//! What ended the receiver of a failed startup, and what that leaves of its command.
use cma_operation_runner::fenced_timeout::RollbackCause;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What a proof states about the receiver of the startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EndedReceiver {
    /// The receiver purged the slot under this fence. Evidence of another kind names no fence.
    Purged { fence: Option<u64> },
    /// The receiver refused the checkout, either at the Open or at the later Purge.
    Checkout { on_purge: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProofRefusal {
    NotAnAgentSlot,
    OtherReservation,
    OtherCause,
}

/// A Purge counts only under its reserved fence, and a checkout refused at the Open only for a refused effect.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal =>
    ensures startup_proof_rule(ended, reserved, cause, refusal),
))]
pub fn proof_refusal(
    ended: EndedReceiver,
    reserved: Option<i64>,
    cause: RollbackCause,
) -> Option<ProofRefusal> {
    match ended {
        EndedReceiver::Purged { fence: None } => Some(ProofRefusal::NotAnAgentSlot),
        EndedReceiver::Purged { fence: Some(fence) } => {
            let own = match reserved {
                Some(reserved) => reserved >= 0 && reserved as u64 == fence,
                None => fence > i64::MAX as u64,
            };
            if own {
                None
            } else {
                Some(ProofRefusal::OtherReservation)
            }
        }
        EndedReceiver::Checkout { on_purge: true } => None,
        EndedReceiver::Checkout { on_purge: false } => match cause {
            RollbackCause::EffectRefused => None,
            RollbackCause::Deadline | RollbackCause::CreateCredentialExpiry => {
                Some(ProofRefusal::OtherCause)
            }
        },
    }
}

/// The Purge reservation as the row of the Agent stores it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StoredReservation<'a, D> {
    Absent,
    Unreadable,
    Held(&'a D),
}

/// The evidence that the row of a starting Agent already stores.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredEvidence<'a, D, M> {
    pub reservation: StoredReservation<'a, D>,
    pub checkout: Option<&'a M>,
}

/// The stored evidence that the final write must still find.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoundEvidence {
    Reservation,
    /// The reservation. The refused checkout is recorded beside it.
    ReservationWithCheckout,
    Checkout,
}

/// A Purge is bound by its own reservation alone, a checkout refused at the Open by its own refusal alone.
#[cfg_attr(verus_keep_ghost, verus_spec(bound =>
    requires stored.reservation matches StoredReservation::Held(held) ==> crate::rules::answers_one_result_to(same_reservation, held),
        stored.checkout matches Some(held) ==> crate::rules::answers_one_result_to(same_checkout, held),
    ensures startup_evidence_rule(ended, stored, same_reservation, same_checkout, bound),
))]
pub fn bound_evidence<D, M>(
    ended: EndedReceiver,
    stored: StoredEvidence<'_, D, M>,
    same_reservation: impl FnOnce(&D) -> bool,
    same_checkout: impl FnOnce(&M) -> bool,
) -> Option<BoundEvidence> {
    if let EndedReceiver::Checkout { on_purge: false } = ended {
        return match (stored.reservation, stored.checkout) {
            (StoredReservation::Absent, Some(held)) => {
                if same_checkout(held) {
                    Some(BoundEvidence::Checkout)
                } else {
                    None
                }
            }
            _ => None,
        };
    }
    match (stored.reservation, stored.checkout) {
        (StoredReservation::Held(held), None) => {
            if !same_reservation(held) {
                return None;
            }
            match ended {
                EndedReceiver::Purged { .. } => Some(BoundEvidence::Reservation),
                EndedReceiver::Checkout { .. } => Some(BoundEvidence::ReservationWithCheckout),
            }
        }
        _ => None,
    }
}

/// The bound evidence and the Agent of a refused checkout.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RefusedOpen<'a, M> {
    pub checkout: Option<&'a M>,
    pub request: Option<&'a str>,
    pub skill_refused: bool,
    pub debts: usize,
    pub receipts: usize,
    pub ready_at: Option<&'a str>,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
}

/// A refused checkout belongs to its own Open request, and that request had no other effect.
#[cfg_attr(verus_keep_ghost, verus_spec(fits =>
    requires open.checkout matches Some(held) ==> crate::rules::answers_one_result_to(same, held),
    ensures startup_refused_open_rule(open, request, same, fits),
))]
pub fn refused_open_fits<M>(
    open: &RefusedOpen<'_, M>,
    request: &str,
    same: impl FnOnce(&M) -> bool,
) -> bool {
    let untouched = matches!(open.request, Some(stored) if stored == request)
        && !open.skill_refused
        && open.debts == 0
        && open.receipts == 0
        && open.ready_at.is_none()
        && open.conversation.is_none()
        && open.generation.is_none();
    match open.checkout {
        Some(held) if untouched => same(held),
        _ => false,
    }
}

/// How the Agent of the startup was created.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartOrigin {
    Manual,
    WorkspaceProfile,
    Lifecycle,
    Trigger,
}

/// The first command stays queued after a refused checkout that a person can repair.
#[cfg_attr(verus_keep_ghost, verus_spec(waits =>
    ensures startup_command_waits_rule(ended, origin, waits),
))]
pub fn command_waits(ended: EndedReceiver, origin: StartOrigin) -> bool {
    match ended {
        EndedReceiver::Purged { .. } => false,
        EndedReceiver::Checkout { .. } => {
            matches!(origin, StartOrigin::Manual | StartOrigin::WorkspaceProfile)
        }
    }
}

/// The first command of a startup with the hold that pays for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FirstCommand<'a, R> {
    pub receipt: Option<&'a R>,
    pub hold: Option<&'a str>,
}

/// The stored command is the claimed one, and a command that stays queued is still pending.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged =>
    requires stored.receipt matches Some(held) ==> claimed.receipt matches Some(named)
            ==> crate::rules::answers_one_result_for(same, held, named),
    ensures startup_command_rule(stored, pending, claimed, waits, same, unchanged),
))]
pub fn command_unchanged<R>(
    stored: FirstCommand<'_, R>,
    pending: bool,
    claimed: FirstCommand<'_, R>,
    waits: bool,
    same: impl FnOnce(&R, &R) -> bool,
) -> bool {
    let hold = match (stored.hold, claimed.hold) {
        (None, None) => true,
        (Some(stored), Some(claimed)) => stored == claimed,
        _ => false,
    };
    match (stored.receipt, claimed.receipt) {
        (None, None) => hold,
        (Some(stored), Some(claimed)) => hold && (pending || !waits) && same(stored, claimed),
        _ => false,
    }
}

/// What the end of a startup does with its first command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandEnd<'a, R> {
    Fail(&'a R),
    Nothing,
    HoldWithoutCommand,
}

/// A command fails with its startup unless it stays queued. A hold without its command is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    ensures startup_command_end_rule(claimed, waits, end),
))]
pub fn command_end<R>(claimed: FirstCommand<'_, R>, waits: bool) -> CommandEnd<'_, R> {
    match (claimed.receipt, claimed.hold) {
        (Some(command), _) => {
            if waits {
                CommandEnd::Nothing
            } else {
                CommandEnd::Fail(command)
            }
        }
        (None, Some(_)) => CommandEnd::HoldWithoutCommand,
        (None, None) => CommandEnd::Nothing,
    }
}
