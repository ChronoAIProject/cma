verus! {
pub open spec fn title_budget_reply_rule<S, E>(
    observed: &Result<Option<u64>, S>,
    unavailable: E,
    result: Result<bool, E>,
) -> bool {
    &&& (result == Ok(true) <==> *observed == Ok(None))
    &&& (result == Ok(false) <==> match *observed {
        Ok(Some(_)) => true,
        _ => false,
    })
    &&& (observed.is_err() ==> result == Err(unavailable))
}
}
