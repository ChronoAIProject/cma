verus! {

pub open spec fn platform_spend_probe_rule(
    previous: Option<(bool, Option<u128>)>,
    action: SpendProbe,
) -> bool {
    let fresh = previous.is_some() && previous.unwrap().1.is_some()
        && previous.unwrap().1.unwrap() < 15_000_000_000;
    match action {
        SpendProbe::Cached(stop) => fresh && previous.unwrap().0 == stop,
        SpendProbe::Evaluate => !fresh,
    }
}

pub open spec fn platform_spend_evaluation_rule<E>(
    previous: Option<bool>,
    observed: Result<Option<bool>, E>,
    action: SpendCompletion<E>,
) -> bool {
    match action {
        SpendCompletion::Record(stop) =>
            observed == Ok(Some(stop)) || (observed == Ok(None) && !stop),
        SpendCompletion::Retry { stop, error } =>
            observed == Err(error) && (stop <==> previous == Some(true)),
    }
}

} // verus!
