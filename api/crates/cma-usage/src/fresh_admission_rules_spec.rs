verus! {

pub open spec fn fresh_control_plan_rule(
    control_open: Option<bool>,
    creates_home: bool,
    plan: FreshControlPlan,
) -> bool {
    match plan {
        FreshControlPlan::Allow => control_open.is_none() || (control_open == Some(true) && !creates_home),
        FreshControlPlan::Paused => control_open == Some(false),
        FreshControlPlan::ReadCeilings => control_open == Some(true) && creates_home,
    }
}

pub open spec fn fresh_home_capacity_rule(
    ceilings: &Result<AdmissionCeilings, ()>,
    deployment: u16,
    plan: FreshHomeCapacity,
) -> bool {
    match (ceilings, plan) {
        (Err(()), FreshHomeCapacity::Unreadable) => true,
        (Ok(ceilings), FreshHomeCapacity::Unlimited) =>
            crate::rules::retained_home_limit_rule(ceilings.retained_homes, deployment, None),
        (Ok(ceilings), FreshHomeCapacity::Bounded { limit, reserve }) =>
            crate::rules::retained_home_limit_rule(ceilings.retained_homes, deployment, Some(limit))
                && reserve == match ceilings.existing_reserve.retained_homes { Some(value) => value, None => 0 },
        _ => false,
    }
}

pub open spec fn fresh_home_activation_rule(
    capacity: FreshHomeCapacity, active: bool, plan: FreshHomePlan,
) -> bool {
    match plan {
        FreshHomePlan::Allow => !active || capacity is Unlimited,
        FreshHomePlan::Refuse => active && capacity is Unreadable,
        FreshHomePlan::CheckRoom { limit, reserve } =>
            active && capacity == FreshHomeCapacity::Bounded { limit, reserve },
    }
}


pub open spec fn fresh_room_available_rule(room: FreshHomeRoom, available: bool) -> bool {
    available == (room is Available)
}


pub open spec fn fresh_home_needs_activation_rule(capacity: FreshHomeCapacity, read: bool) -> bool {
    read == (capacity is Unreadable || capacity is Bounded)
}

}
