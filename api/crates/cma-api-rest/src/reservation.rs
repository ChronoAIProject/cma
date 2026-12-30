//! Select a REST operation's next action from the store's reservation result.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reservation_spec.rs");

use crate::IdempotencyProblem;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Reservation<T> {
    Acquired,
    Pending,
    RecoveryRequired,
    Complete(T),
    FingerprintMismatch,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReservationAction<T> {
    Execute,
    Fenced(IdempotencyProblem),
    Replay(T),
    Refuse(IdempotencyProblem),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_action_rule(input, result)))]
pub fn reservation_action<T>(input: Reservation<T>) -> ReservationAction<T> {
    match input {
        Reservation::Acquired => ReservationAction::Execute,
        Reservation::Pending => ReservationAction::Fenced(IdempotencyProblem::Pending),
        Reservation::RecoveryRequired => {
            ReservationAction::Fenced(IdempotencyProblem::RecoveryRequired)
        }
        Reservation::Complete(bytes) => ReservationAction::Replay(bytes),
        Reservation::FingerprintMismatch => ReservationAction::Refuse(IdempotencyProblem::Reused),
    }
}

/// Select the REST action from the store's actual reservation result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_reservation_rule(input, result)))]
pub fn stored_reservation_action(
    input: cma_types::OperationReservation,
) -> ReservationAction<Vec<u8>> {
    use cma_types::OperationReservation;
    let reservation = match input {
        OperationReservation::Acquired => Reservation::Acquired,
        OperationReservation::Pending => Reservation::Pending,
        OperationReservation::RecoveryRequired => Reservation::RecoveryRequired,
        OperationReservation::FingerprintMismatch => Reservation::FingerprintMismatch,
        OperationReservation::Complete(bytes) => Reservation::Complete(bytes),
    };
    reservation_action(reservation)
}
