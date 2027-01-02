verus! {

pub open spec fn provision_reserved_home_release_result<Home, Source, Canary, Error, Stale>(
    observed: ReservedHomeObservation<'_, Home, Source, Canary, Error, Stale>,
    action: ReservedHomeAction<'_, Home, Source, Error>,
) -> bool {
    use ReservedHomeAction as Action;
    use ReservedHomeObservation as Observation;

    match observed {
        Observation::Start { has_home, request } => {
            &&& (has_home ==> action is Keep)
            &&& (!has_home ==> action == Action::CheckPlacement(request))
        },
        Observation::Placement(request, Ok(())) => action == Action::Reserve(request),
        Observation::Placement(_, Err(error)) => action == Action::Refuse(error),
        Observation::Reserved { home: Err(error), .. } => action == Action::Refuse(error),
        Observation::Reserved {
            home: Ok(home), requires_current, canary, source, release,
        } => {
            let check = requires_current && canary is None && source is Some && release is Some;
            &&& (check ==> action == Action::CheckCurrent(home, source->0, release->0))
            &&& (!check ==> action == Action::Save(home, None))
        },
        Observation::Current { home, source, release, result } => {
            &&& (result is Ok ==> action == Action::Save(home, Some(release)))
            &&& (result is Err ==> action == Action::Refresh(source))
        },
    }
}

}
