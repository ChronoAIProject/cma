//! Decide the next effect from the original MongoDB result and prepaid receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("request_budget_outcome_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RequestBudgetWrite<Wait, Driver, Receipt> {
    Admit,
    ReadWait(Wait),
    Retry,
    Confirm { error: Driver, receipt: Receipt },
    Refuse(Driver),
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures request_budget_write_rule(result, receipt, session, next)))]
pub fn request_budget_write<Wait, Driver, Receipt>(
    result: Result<Option<Wait>, (Driver, bool, bool)>,
    receipt: Option<Receipt>,
    session: bool,
) -> RequestBudgetWrite<Wait, Driver, Receipt> {
    match result {
        Ok(None) => RequestBudgetWrite::Admit,
        Ok(Some(wait)) => RequestBudgetWrite::ReadWait(wait),
        Err((_, true, _)) => RequestBudgetWrite::Retry,
        Err((error, false, concern)) => match receipt {
            Some(receipt) if concern && session => RequestBudgetWrite::Confirm { error, receipt },
            _ => RequestBudgetWrite::Refuse(error),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures request_budget_confirmed_rule(readback, confirmed)))]
pub fn request_budget_confirmed<T, Error>(readback: Result<Option<T>, Error>) -> bool {
    matches!(readback, Ok(Some(_)))
}
