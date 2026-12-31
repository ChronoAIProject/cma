//! Preserve read-view time and pagination inputs for Sandbox usage routes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_usage_rules_spec.rs");

/// Usage totals cannot precede the Sandbox's latest observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_usage_observation_rule(requested, observed, result)))]
pub fn sandbox_usage_observation_time(requested: u64, observed: u64) -> u64 {
    if requested < observed {
        observed
    } else {
        requested
    }
}

/// Forward the exact continuation and use the usage default only for an omitted limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_usage_page_rule(limit, cursor, result)))]
pub fn sandbox_usage_page<T>(limit: Option<u16>, cursor: &Option<T>) -> (u16, &Option<T>) {
    (crate::page_limit(limit, 50), cursor)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct UsageHourConversion {
    pub count: u64,
    pub units_per_hour: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SandboxUsageDisplay {
    pub uptime_seconds: u64,
    pub cpu: UsageHourConversion,
    pub memory: UsageHourConversion,
    pub disk: UsageHourConversion,
}

/// Project the original resource-time counters and their exact hour conversions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_usage_display_rule(
    uptime, cpu, memory, disk, result
)))]
pub fn sandbox_usage_display(uptime: u64, cpu: u64, memory: u64, disk: u64) -> SandboxUsageDisplay {
    SandboxUsageDisplay {
        uptime_seconds: uptime,
        cpu: UsageHourConversion {
            count: cpu,
            units_per_hour: 3_600_000,
        },
        memory: UsageHourConversion {
            count: memory,
            units_per_hour: 3_686_400,
        },
        disk: UsageHourConversion {
            count: disk,
            units_per_hour: 3_600,
        },
    }
}

/// Preserve the epoch-second observation, with zero for a failed conversion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_usage_clock_rule(observed, result)))]
pub fn sandbox_usage_clock_seconds<E>(observed: Result<u64, E>) -> u64 {
    match observed {
        Ok(seconds) => seconds,
        Err(_) => 0,
    }
}
