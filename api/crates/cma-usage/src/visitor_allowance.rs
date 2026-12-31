use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("visitor_allowance_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const DAY_SECONDS: u64 = 86_400;

/// Deployment policy; never part of a retained Launch or public request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LaunchAdmissionPolicy {
    #[default]
    Baseline,
    VisitorAllowance,
}

/// Return the UTC day and next midnight for an admitted Launch timestamp.
// formal: core — Convert the verified UTC day and next midnight to the existing time type. | visitor_allowance::visitor_day_bounds
pub fn visitor_launch_day(created_at_seconds: u64) -> (u64, SystemTime) {
    let (day, next_midnight) = visitor_day_bounds(created_at_seconds);
    // Preserve the original build profile's overflow behavior for arbitrary input.
    let reset_at = next_midnight.unwrap_or_else(|| (day + 1) * DAY_SECONDS);
    (day, UNIX_EPOCH + Duration::from_secs(reset_at))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures visitor_day_bounds_rule(timestamp, result)
))]
pub fn visitor_day_bounds(timestamp: u64) -> (u64, Option<u64>) {
    let day = timestamp / DAY_SECONDS;
    (day, (day + 1).checked_mul(DAY_SECONDS))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn utc_day_and_reset_follow_midnight() {
        assert_eq!(
            visitor_launch_day(86_399),
            (0, UNIX_EPOCH + Duration::from_secs(86_400))
        );
        assert_eq!(
            visitor_launch_day(86_400),
            (1, UNIX_EPOCH + Duration::from_secs(172_800))
        );
        assert_eq!(visitor_day_bounds(0), (0, Some(86_400)));
        assert_eq!(visitor_day_bounds(u64::MAX), (213_503_982_334_601, None));
    }
}
