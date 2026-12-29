verus! {

pub open spec fn readiness_result_rule<E>(observation: Option<(u128, Option<E>)>, max_age: u128, result: Readiness<E>) -> bool {
    match result {
        Readiness::Pending => observation.is_none(),
        Readiness::Stale => match observation { Some((age, _)) => age >= max_age, None => false },
        Readiness::Failed(reason) => match observation { Some((age, Some(failure))) => age < max_age && failure == reason, _ => false },
        Readiness::Ready => match observation { Some((age, None)) => age < max_age, _ => false },
    }
}

}
