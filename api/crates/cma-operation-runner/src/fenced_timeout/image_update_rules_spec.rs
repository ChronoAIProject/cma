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


pub open spec fn target_stop_result<P, E>(
    closed_launch: Option<P>,
    observed: Result<(), E>,
    plan: TargetStop<P>,
) -> bool {
    match plan {
        TargetStop::OriginalAlreadyStopped { closed_launch: retained } =>
            observed is Ok && retained == closed_launch,
        TargetStop::StopTarget { closed_launch: retained } =>
            observed is Err && closed_launch == Some(retained),
        TargetStop::StopOriginal =>
            observed is Err && closed_launch is None,
    }
}

}
