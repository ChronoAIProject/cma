use cma_usage::budget::{BudgetError, TurnReservation};
use cma_usage::budget::parent_certification::{debit_correction, pending_liability};
use vstd::prelude::*;

verus! {

pub fn check_pending_liability(reservation: &TurnReservation)
    requires reservation.reserved_units == 100, reservation.observed == 30,
{
    let boundary = pending_liability(reservation, 30);
    assert(boundary == Ok(100)); // checks pending_liability_rule as parent_pending_liability with check_pending_liability in budget_parent::retained_certification_amounts_keep_signed_boundaries
    let final_charge = pending_liability(reservation, 101);
    assert(final_charge == Ok(101));
    let below_observed = pending_liability(reservation, 29);
    assert(below_observed == Err(BudgetError::Unavailable));
    let above_signed = pending_liability(reservation, (i64::MAX as u64) + 1);
    assert(above_signed == Err(BudgetError::Unavailable));
}

pub fn check_debit_correction() {
    let credit = debit_correction(9, 12);
    assert(credit matches Ok(delta) && delta == -3); // checks debit_correction_rule as parent_debit_correction with check_debit_correction in budget_parent::retained_certification_amounts_keep_signed_boundaries
    let increase = debit_correction(12, 9);
    assert(increase == Ok(3));
    let maximum_credit = debit_correction(0, i64::MAX as u64);
    assert(maximum_credit matches Ok(delta) && delta == -i64::MAX);
    let unavailable = debit_correction(0, (i64::MAX as u64) + 1);
    assert(unavailable == Err(BudgetError::Unavailable));
}

}
