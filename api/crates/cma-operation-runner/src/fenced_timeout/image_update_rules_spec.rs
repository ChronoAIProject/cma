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


pub open spec fn anchor_budget_result(deadline: i64, now: i64, remaining: Option<u64>) -> bool {
    let interval = deadline as int - now as int;
    match remaining {
        Some(ms) => 0 < interval && interval <= i64::MAX as int && ms as int == interval,
        None => interval <= 0 || (i64::MAX as int) < interval,
    }
}

pub open spec fn anchor_attempt_result<R, Delay, Wake>(
    attempt: Option<Result<R, PhaseBError<Delay, Wake>>>,
    next: AnchorNext<R>,
) -> bool {
    match next {
        AnchorNext::PublishReopen(receipt) => attempt == Some(Ok(receipt)),
        AnchorNext::Yield => attempt matches Some(Err(PhaseBError::CustodyLost)),
        AnchorNext::RetainedRuntimeUnverified =>
            attempt matches Some(Err(PhaseBError::RetainedRuntimeUnverified)),
        AnchorNext::ReadServerTime => match attempt {
            None => true,
            Some(Err(error)) => !(error is CustodyLost || error is RetainedRuntimeUnverified),
            _ => false,
        },
    }
}


pub open spec fn anchor_park_result<P, Delay, Wake>(
    source_stop: Result<(), PhaseBError<Delay, Wake>>,
    original_generation: Option<u64>,
    source_generation: u64,
    closed_launch: Option<P>,
    plan: AnchorPark<PhaseBError<Delay, Wake>>,
) -> bool {
    match plan {
        AnchorPark::KeepOriginal =>
            source_stop is Ok && original_generation == Some(source_generation),
        AnchorPark::ParkSource =>
            source_stop is Ok && original_generation != Some(source_generation),
        AnchorPark::SuspendAnchor =>
            (source_stop matches Err(error) && !(error is CustodyLost)) && closed_launch is Some,
        AnchorPark::Refuse(error) =>
            source_stop == Err(error) && (error is CustodyLost || closed_launch is None),
    }
}


pub open spec fn park_decision_result<P, E>(
    predecessor: P, reservation: Result<bool, E>, decision: ParkDecision<P, E>,
) -> bool {
    match decision {
        ParkDecision::Park(retained) => reservation == Ok(true) && retained == predecessor,
        ParkDecision::Yield => reservation == Ok(false),
        ParkDecision::Refuse(error) => reservation == Err(error),
    }
}

}
