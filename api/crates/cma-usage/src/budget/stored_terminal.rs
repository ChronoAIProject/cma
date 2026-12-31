use super::TurnReservation;
use crate::completeness_contract::text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stored_terminal_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PLATFORM_COUNTER_COUNT: u16 = 16;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    v2_parent_rule(cohort, generation, shard, result),
))]
pub fn v2_parent(cohort: &str, generation: Option<u64>, shard: Option<u16>) -> bool {
    if !text(cohort) {
        return false;
    }
    let Some(generation) = generation else {
        return false;
    };
    if generation == 0 {
        return false;
    }
    match shard {
        Some(shard) => shard < PLATFORM_COUNTER_COUNT,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum DebitSource {
    Certified,
    Conservative,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredDebit {
    pub source: DebitSource,
    pub units: u64,
    pub at: u64,
    pub owner_day: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConservativeBooking {
    pub debit: StoredDebit,
    pub expected_units: u64,
    pub observed_units: u64,
}

/// A present debit field must decode to a debit or preserve the decoder error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    present_debit_rule(decoded, result),
))]
pub fn require_present_debit<T, E>(decoded: Result<T, E>) -> Result<Option<T>, E> {
    match decoded {
        Ok(debit) => Ok(Some(debit)),
        Err(error) => Err(error),
    }
}

impl ConservativeBooking {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        conservative_booking_covers_rule(self, result),
    ))]
    pub fn covers_observed(&self) -> bool {
        self.debit.units >= self.observed_units
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures v2_enrollment_rule(reservation, result)))]
pub fn v2_enrolled(reservation: &TurnReservation) -> bool {
    if reservation.settled
        || reservation.final_usage_known
        || reservation.final_model_calls.is_some()
    {
        return false;
    }
    reservation.reserved_units >= reservation.observed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    v2_awaiting_booking_rule(reservation, debit, result),
))]
pub fn v2_awaiting_booking(
    reservation: &TurnReservation,
    debit: StoredDebit,
) -> Option<ConservativeBooking> {
    if reservation.final_usage_known
        || reservation.final_model_calls.is_some()
        || !reservation.settled
    {
        return None;
    }
    match debit.source {
        DebitSource::Certified => None,
        DebitSource::Conservative => Some(ConservativeBooking {
            debit,
            expected_units: reservation.reserved_units,
            observed_units: reservation.observed,
        }),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    stored_pending_rule(reservation, final_units, result),
))]
pub fn pending_terminal(reservation: &TurnReservation, final_units: u64) -> bool {
    if reservation.final_usage_known
        || reservation.final_model_calls.is_some()
        || reservation.settled
    {
        return false;
    }
    let reserved = reservation.reserved_units;
    reservation.observed <= final_units && final_units <= reserved && reserved <= i64::MAX as u64
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    v2_conflict_budget_rule(reservation, result),
))]
pub fn v2_conflict_budget(reservation: &TurnReservation) -> bool {
    reservation.reserved_units >= reservation.observed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConflictPlan {
    Refuse,
    AcceptUnbooked,
    CheckBooking(ConservativeBooking),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    stored_conflict_rule(reservation, final_units, debit, result),
))]
pub fn conflict_plan(
    reservation: &TurnReservation,
    final_units: u64,
    debit: Option<StoredDebit>,
) -> ConflictPlan {
    if reservation.final_usage_known
        || reservation.final_model_calls.is_some()
        || reservation.reserved_units < final_units
        || reservation.observed <= final_units
    {
        return ConflictPlan::Refuse;
    }
    match (reservation.settled, debit) {
        (false, None) => ConflictPlan::AcceptUnbooked,
        (true, Some(debit)) if matches!(debit.source, DebitSource::Conservative) => {
            ConflictPlan::CheckBooking(ConservativeBooking {
                debit,
                expected_units: reservation.reserved_units,
                observed_units: reservation.observed,
            })
        }
        _ => ConflictPlan::Refuse,
    }
}
