use super::{
    parent_certification::debit_correction,
    stored_terminal::{DebitSource, StoredDebit},
    TurnReservation,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stored_applied_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AppliedBooking {
    pub debit: StoredDebit,
    pub expected_units: u64,
    pub final_units: u64,
    pub correction: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    applied_booking_rule(reservation, final_units, receipt_calls, debit, correction, result),
))]
pub fn applied_booking(
    reservation: &TurnReservation,
    final_units: u64,
    receipt_calls: u64,
    debit: StoredDebit,
    correction: i64,
) -> Option<AppliedBooking> {
    if !reservation.settled
        || !reservation.final_usage_known
        || reservation.final_model_calls != Some(receipt_calls)
        || reservation.observed != final_units
    {
        return None;
    }
    let expected_units = match debit.source {
        DebitSource::Certified if final_units > reservation.reserved_units => return None,
        DebitSource::Certified => final_units,
        DebitSource::Conservative => reservation.reserved_units,
    };
    Some(AppliedBooking {
        debit,
        expected_units,
        final_units,
        correction,
    })
}

impl AppliedBooking {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures applied_correction_rule(self, result)))]
    pub fn matches_correction(&self) -> bool {
        match debit_correction(self.final_units, self.debit.units) {
            Ok(delta) => delta == self.correction,
            Err(_) => false,
        }
    }
}

/// An applied correction holds only with its booking plan, its accounting day and the exact signed difference.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires applied_booking_answers(reservation, final_units, receipt_calls, debit, correction, booked),
    ensures applied_booking_holds_rule(reservation, final_units, receipt_calls, debit, correction, booked, result),
))]
pub fn applied_booking_holds<B: FnOnce(StoredDebit, u64) -> bool>(
    reservation: &TurnReservation,
    final_units: u64,
    receipt_calls: u64,
    debit: StoredDebit,
    correction: i64,
    booked: B,
) -> bool {
    match applied_booking(reservation, final_units, receipt_calls, debit, correction) {
        Some(plan) => booked(plan.debit, plan.expected_units) && plan.matches_correction(),
        None => false,
    }
}
