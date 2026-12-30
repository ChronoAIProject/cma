//! Inclusive observation bounds and the exclusive expiry of a qualification window.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("time_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClockReading<'a> {
    pub clock: &'a str,
    pub earliest: u128,
    pub latest: u128,
    pub monotonic: Option<u128>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == valid_window_rule(opened, expires)))]
pub fn valid_window(opened: u128, expires: u128) -> bool {
    opened < expires
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == valid_stamp_rule(utc, uncertainty)))]
pub fn valid_stamp(utc: u128, uncertainty: u128) -> bool {
    utc > uncertainty
}

/// Both operands come from TimestampNs, whose constructor limits them to 30 digits.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires timestamp_range(utc, uncertainty),
    ensures result == bounds_rule(utc, uncertainty)
))]
pub fn bounds(utc: u128, uncertainty: u128) -> (u128, u128) {
    (utc.saturating_sub(uncertainty), utc + uncertainty)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Timing {
    Valid,
    Expired,
    Invalid,
    Ambiguous,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == observation_rule(opened, expires, now, stamp, renewal_ms)
))]
pub fn within_window(
    opened: u128,
    expires: u128,
    now: u128,
    stamp: ClockReading<'_>,
    renewal_ms: Option<i64>,
) -> Timing {
    if now >= expires {
        return Timing::Expired;
    }
    if stamp.latest < opened || stamp.earliest > now {
        return Timing::Invalid;
    }
    if stamp.earliest < opened || stamp.latest > now {
        return Timing::Ambiguous;
    }
    if let Some(ms) = renewal_ms {
        if ms < 0 {
            return Timing::Invalid;
        }
        let deadline = ms as u128 * 1_000_000;
        if deadline <= stamp.earliest {
            return Timing::Invalid;
        }
        if deadline <= stamp.latest {
            return Timing::Ambiguous;
        }
    }
    Timing::Valid
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Order {
    BeforeOrEqual,
    After,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == order_rule(first, second)))]
pub fn order(first: ClockReading<'_>, second: ClockReading<'_>) -> Order {
    if first.clock == second.clock {
        if let (Some(a), Some(b)) = (first.monotonic, second.monotonic) {
            return if a <= b {
                Order::BeforeOrEqual
            } else {
                Order::After
            };
        }
    }
    if first.latest <= second.earliest {
        Order::BeforeOrEqual
    } else if first.earliest > second.latest {
        Order::After
    } else {
        Order::Unknown
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FaultTiming {
    Invalid,
    Ambiguous,
    Valid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == fault_rule(opened, now, begin, observed, end)
))]
pub fn fault_window(
    opened: u128,
    now: u128,
    begin: ClockReading<'_>,
    observed: ClockReading<'_>,
    end: ClockReading<'_>,
) -> FaultTiming {
    let leading = order(begin, observed);
    let trailing = order(observed, end);
    if matches!(leading, Order::After)
        || matches!(trailing, Order::After)
        || begin.latest < opened
        || end.earliest > now
    {
        FaultTiming::Invalid
    } else if matches!(leading, Order::Unknown)
        || matches!(trailing, Order::Unknown)
        || begin.earliest < opened
        || end.latest > now
    {
        FaultTiming::Ambiguous
    } else {
        FaultTiming::Valid
    }
}
