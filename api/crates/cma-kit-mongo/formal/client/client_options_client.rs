use cma_kit_mongo::client_options::application_pool_limits;

verus! {

pub fn check_application_pool_limits(maximum: Option<u32>, minimum: Option<u32>) {
    let limits = application_pool_limits(maximum, minimum, 64, 24);
    let ghost expected_maximum = match maximum { Some(value) => value, None => 64u32 };
    let ghost expected_minimum = match minimum {
        Some(value) => value,
        None if expected_maximum < 24 => expected_maximum,
        None => 24u32,
    };
    assert(limits == (expected_maximum, expected_minimum)); // checks application_pool_limits_rule with check_application_pool_limits in client_options::application_defaults_preserve_explicit_limits_and_cap_the_default_minimum
}

}
