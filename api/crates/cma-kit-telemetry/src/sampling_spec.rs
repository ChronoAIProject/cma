verus! {
pub open spec fn unix_elapsed_rule<T>(elapsed: Option<T>, zero: T, selected: T) -> bool {
    match elapsed {
        Some(duration) => selected == duration,
        None => selected == zero,
    }
}

pub open spec fn sample_registration_rule(registration: (&str, &str, Option<&str>)) -> bool {
    &&& registration.0@ == "cma_telemetry_sample_timestamp_seconds"@
    &&& registration.1@ == "cma::telemetry"@
    &&& match registration.2 {
        Some(module) => module@ == "cma::telemetry"@,
        None => false,
    }
}
}
