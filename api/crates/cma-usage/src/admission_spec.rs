verus! {

pub open spec fn effective_home_limit_rule(
    ceilings: &AdmissionCeilings, deployment: u16, result: Option<u32>,
) -> bool {
    if deployment == 0 {
        result == ceilings.retained_homes
    } else {
        match ceilings.retained_homes {
            None => result == Some(deployment as u32),
            Some(homes) => match result {
                Some(capacity) => capacity <= homes && capacity <= deployment
                    && (capacity == homes || capacity == deployment),
                None => false,
            },
        }
    }
}

}
