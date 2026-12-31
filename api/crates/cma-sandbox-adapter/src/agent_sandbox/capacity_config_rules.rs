#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_config_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapacityBounds {
    pub stream_limit: usize,
    pub stream_reserve: usize,
    pub request_limit: usize,
    pub request_reserve: usize,
    pub session_limit: usize,
    pub session_reserve: usize,
    pub queue_limit: usize,
    pub queue_wait_ns: u128,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacityConfigurationError {
    StreamLimit,
    StreamReserve,
    RequestLimit,
    RequestReserve,
    SessionLimit,
    SessionReserve,
    QueueLimit,
    QueueWait,
}

/// The first invalid deployed capacity setting in the serving validation order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures configuration_fault_rule(bounds, result)))]
pub fn configuration_fault(bounds: CapacityBounds) -> Option<CapacityConfigurationError> {
    use CapacityConfigurationError::*;

    if bounds.stream_limit == 0 || bounds.stream_limit > 4_096 {
        Some(StreamLimit)
    } else if bounds.stream_reserve >= bounds.stream_limit {
        Some(StreamReserve)
    } else if bounds.request_limit == 0 || bounds.request_limit > 4_096 {
        Some(RequestLimit)
    } else if bounds.request_reserve >= bounds.request_limit {
        Some(RequestReserve)
    } else if bounds.session_limit < 16 || bounds.session_limit > 128 {
        Some(SessionLimit)
    } else if bounds.session_reserve >= 16 {
        Some(SessionReserve)
    } else if bounds.queue_limit > 1_024 {
        Some(QueueLimit)
    } else if bounds.queue_wait_ns < 1_000_000 || bounds.queue_wait_ns > 60_000_000_000 {
        Some(QueueWait)
    } else {
        None
    }
}

/// Even an invalid unvalidated limit or reserve has a well-defined usable count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures usable_capacity_rule(limit, reserve, result)))]
pub fn usable_capacity(limit: usize, reserve: usize) -> usize {
    if reserve >= limit {
        0
    } else {
        limit - reserve
    }
}

/// Ownership can reserve at least four but cannot fill the default 16-slot pool.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_reserve_rule(configured, result)))]
pub fn session_reserve(configured: usize) -> usize {
    if configured < 4 {
        4
    } else if configured > 15 {
        15
    } else {
        configured
    }
}

/// Use one quarter of the request cap within the default headroom and keep one ordinary slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures default_request_reserve_rule(limit, result)))]
pub fn default_request_reserve(limit: usize) -> usize {
    if limit < 2 {
        return 0;
    }
    let quarter = limit / 4;
    let bounded = if quarter < 1 {
        1
    } else if quarter > 8 {
        8
    } else {
        quarter
    };
    if bounded < limit {
        bounded
    } else {
        limit - 1
    }
}

/// Unpooled calls protect at least the default or configured reserve, capped at the physical limit minus one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unpooled_request_reserve_rule(limit, configured, result)))]
pub fn unpooled_request_reserve(limit: usize, configured: usize) -> usize {
    let default = default_request_reserve(limit);
    let proposed = if default > configured { default } else { configured };
    let capacity = usable_capacity(limit, 1);
    if proposed > capacity {
        capacity
    } else {
        proposed
    }
}

/// The larger placed demand reserves one additional Ready instance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    required_ready_count_rule(stream_instances, request_instances, result),
))]
pub fn required_ready_count(
    stream_instances: usize,
    request_instances: usize,
) -> Option<usize> {
    let larger = if stream_instances >= request_instances {
        stream_instances
    } else {
        request_instances
    };
    if larger == usize::MAX {
        None
    } else {
        Some(larger + 1)
    }
}
