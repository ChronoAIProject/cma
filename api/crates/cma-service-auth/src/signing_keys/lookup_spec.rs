verus! {

pub open spec fn lookup_plan<K, F, E, D>(
    current: Option<(K, bool)>,
    flight: Option<F>,
    cooldown: Option<D>,
    failure: Option<E>,
    result: Lookup<K, F, E, D>,
) -> bool {
    let hit = current.is_some() && current->Some_0.1;
    let may_admit = !hit && flight.is_none();
    let gated = may_admit && cooldown.is_some();
    match result {
        Lookup::Cached(keys) => hit && keys == current->Some_0.0,
        Lookup::Join(joined) => !hit && flight == Some(joined),
        Lookup::StartRefresh => may_admit && cooldown.is_none(),
        Lookup::UnknownKey => gated && current.is_some(),
        Lookup::Throttled => gated && current.is_none() && failure.is_none(),
        Lookup::Cooldown(error, gate) => may_admit && current.is_none()
            && cooldown == Some(gate) && failure == Some(error),
    }
}

}
