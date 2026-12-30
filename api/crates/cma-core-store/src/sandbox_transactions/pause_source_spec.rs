verus! {

pub open spec fn pause_suspend_source(target: &PauseTarget, actual: &PauseObservation, result: bool) -> bool {
    let pinned = (target.runtime@, Some(target.boot@), target.home@,
        Some(target.generation), target.generation, Some(actual.bound_image@));
    let observed = (actual.runtime@,
        match actual.boot { Some(boot) => Some(boot@), None => None },
        actual.home@, actual.generation, actual.generation_high_water,
        match actual.stored_image { Some(image) => Some(image@), None => None });
    result == (observed == pinned)
}

pub open spec fn pause_inactivity_admission(
    requested_at: Option<u64>, eligible_at: Option<u64>, always_on: Option<bool>, result: bool,
) -> bool {
    result == (requested_at is Some && eligible_at is Some
        && requested_at->Some_0 >= eligible_at->Some_0 && always_on != Some(true))
}

}
