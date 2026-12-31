#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("diagnostic_freshness_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InfrastructureRead {
    Unavailable,
    Retain,
    Stale,
}

/// Classify the observation for the retained infrastructure row.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures infrastructure_read_rule(record, cutoff, result)
))]
pub fn infrastructure_read(record: Option<Option<u64>>, cutoff: u64) -> InfrastructureRead {
    match record {
        None => InfrastructureRead::Unavailable,
        Some(Some(observed_at)) if cutoff.saturating_sub(observed_at) <= 90 => {
            InfrastructureRead::Retain
        }
        Some(_) => InfrastructureRead::Stale,
    }
}

/// Numeric f64 equality for projected optional fields, including signed zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures option_binary64_equal_rule(left, right, result)
))]
pub fn option_binary64_equal(left: Option<u64>, right: Option<u64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => {
            let left_magnitude = left % 9_223_372_036_854_775_808;
            let right_magnitude = right % 9_223_372_036_854_775_808;
            (left_magnitude == 0 && right_magnitude == 0)
                || (left == right && left_magnitude <= 0x7ff0_0000_0000_0000)
        }
        (None, None) => true,
        _ => false,
    }
}
