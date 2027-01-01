verus! {

pub open spec fn lifecycle_route_member_rule(
    installed: Option<&str>, fallback: Option<&str>, result: Option<&str>,
) -> bool {
    match (installed, fallback, result) {
        (Some(member), _, Some(output)) => output@ == member@,
        (None, Some(member), Some(output)) => output@ == member@,
        (None, None, None) => true,
        _ => false,
    }
}

pub open spec fn lifecycle_child_admission_rule(
    installed_member: Option<&str>, lease_token: &str, result: Option<&str>,
) -> bool {
    match result {
        Some(output) => installed_member.is_some() && output@ == lease_token@,
        None => installed_member.is_none(),
    }
}

pub open spec fn lifecycle_routing_effect_rule<T>(
    installed: Option<T>, result: LifecycleRoutingEffect<T>,
) -> bool {
    match result {
        LifecycleRoutingEffect::Unscoped => installed.is_none(),
        LifecycleRoutingEffect::Scoped(routing) => installed == Some(routing),
    }
}

}
