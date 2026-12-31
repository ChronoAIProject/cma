verus! {

pub open spec fn poke_recent_wake_rule<T>(
    warm_pool: bool,
    recent: &Option<T>,
    next: &Result<Option<T>, ()>,
) -> bool {
    match next {
        Ok(Some(until)) => warm_pool && recent == &Some(*until),
        Ok(None) => recent is None,
        Err(()) => !warm_pool && recent is Some,
    }
}

}
