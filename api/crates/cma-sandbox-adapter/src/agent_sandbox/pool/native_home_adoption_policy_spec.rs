verus! {

pub open spec fn runtime_home_precedence_rule<E>(
    policy: Option<&E>, home: Option<&E>, binding_hold: bool, result: Option<&E>,
) -> bool {
    result == match (binding_hold, home) {
        (true, Some(error)) => Some(error),
        _ => policy,
    }
}

}
