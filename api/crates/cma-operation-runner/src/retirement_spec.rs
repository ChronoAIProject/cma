verus! {

pub open spec fn inactive_retirement_may_read_result(retiring: Option<bool>, read: bool) -> bool {
    read <==> retiring == Some(false)
}

pub open spec fn inactive_handoff_result<Error>(
    observed: Result<bool, Error>,
    plan: InactiveHandoff<Error>,
) -> bool {
    &&& ((plan is ClearTiming) <==> observed == Ok(true))
    &&& ((plan is KeepTiming) <==> observed == Ok(false))
    &&& (observed matches Err(error) ==> plan == InactiveHandoff::Contain(error))
}

}
