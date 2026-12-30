verus! {

pub open spec fn start_target_result<P, E>(
    read: Result<Option<P>, E>,
    plan: Result<StartTarget<P>, E>,
) -> bool {
    match plan {
        Ok(StartTarget::Replay(retained)) => read == Ok(Some(retained)),
        Ok(StartTarget::ReadOriginalStop) => read == Ok(None),
        Err(error) => read == Err(error),
    }
}

pub open spec fn original_stop_result<S, E>(
    observed: Result<Option<S>, E>,
    plan: Result<OriginalStop, E>,
) -> bool {
    match plan {
        Ok(OriginalStop::ReserveTarget) => observed matches Ok(Some(_)),
        Ok(OriginalStop::SuspendThenReserve) => observed == Ok(None),
        Err(error) => observed == Err(error),
    }
}

}
