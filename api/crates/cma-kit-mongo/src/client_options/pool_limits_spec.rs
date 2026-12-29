verus! {

pub open spec fn application_pool_limits_rule(
    maximum: Option<u32>,
    minimum: Option<u32>,
    default_maximum: u32,
    target_minimum: u32,
    result: (u32, u32),
) -> bool {
    &&& match maximum {
        Some(explicit) => result.0 == explicit,
        None => result.0 == default_maximum,
    }
    &&& match minimum {
        Some(explicit) => result.1 == explicit,
        None => result.1 <= target_minimum && result.1 <= result.0
            && (result.1 == target_minimum || result.1 == result.0),
    }
}

}
