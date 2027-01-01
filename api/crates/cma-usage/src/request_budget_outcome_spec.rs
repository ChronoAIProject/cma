verus! {

pub open spec fn request_budget_write_rule<Wait, Driver, Receipt>(
    result: Result<Option<Wait>, (Driver, bool, bool)>,
    receipt: Option<Receipt>,
    session: bool,
    next: RequestBudgetWrite<Wait, Driver, Receipt>,
) -> bool {
    match result {
        Ok(None) => next is Admit,
        Ok(Some(wait)) => next == RequestBudgetWrite::ReadWait(wait),
        Err((error, duplicate, concern)) => {
            if duplicate {
                next is Retry
            } else {
                match receipt {
                    Some(id) if concern && session => next == RequestBudgetWrite::Confirm { error, receipt: id },
                    _ => next == RequestBudgetWrite::Refuse(error),
                }
            }
        },
    }
}

pub open spec fn request_budget_confirmed_rule<T, Error>(
    readback: Result<Option<T>, Error>, confirmed: bool,
) -> bool {
    confirmed == (readback matches Ok(Some(_)))
}

}
