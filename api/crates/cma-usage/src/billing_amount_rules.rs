//! The admitted interval and ordered quantities for a provider usage batch.

use crate::{
    billing_day_rules::{billing_day_slice, BillingDaySlice},
    usage_amount::{Allocation, UsageError, UsageTotals},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("billing_amount_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BillingInterval {
    Admitted,
    Inverted,
    Overflow,
    QuantityMismatch,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retained_billing_interval_rule(start, end, allocation, stored, result)
))]
pub fn retained_billing_interval(
    start: u64,
    end: u64,
    allocation: &Allocation,
    stored: &UsageTotals,
) -> BillingInterval {
    let Some(elapsed) = end.checked_sub(start) else {
        return BillingInterval::Inverted;
    };
    let Ok(actual) = allocation.usage(elapsed) else {
        return BillingInterval::Overflow;
    };
    if actual.uptime_seconds == stored.uptime_seconds
        && actual.cpu_millis_seconds == stored.cpu_millis_seconds
        && actual.memory_mib_seconds == stored.memory_mib_seconds
        && actual.disk_gib_seconds == stored.disk_gib_seconds
    {
        BillingInterval::Admitted
    } else {
        BillingInterval::QuantityMismatch
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BilledResource {
    Cpu,
    Memory,
    Disk,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MetricCharge {
    pub resource: BilledResource,
    pub amount: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(charge => ensures
    billing_positive_amount_rule(resource, amount, charge)
))]
pub fn billing_positive_amount(resource: BilledResource, amount: u64) -> Option<MetricCharge> {
    if amount == 0 {
        None
    } else {
        Some(MetricCharge { resource, amount })
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(charges => ensures
    billing_metric_order_rule(totals, charges)
))]
pub fn billing_metric_order(totals: &UsageTotals) -> [Option<MetricCharge>; 3] {
    [
        billing_positive_amount(BilledResource::Cpu, totals.cpu_millis_seconds),
        billing_positive_amount(BilledResource::Memory, totals.memory_mib_seconds),
        billing_positive_amount(BilledResource::Disk, totals.disk_gib_seconds),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    billing_provider_limit_rule(events, allowed)
))]
pub fn billing_provider_limit(events: usize) -> bool {
    events <= 1_000
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const METRICS: [&str; 3] = [
    "cma_sandbox_cpu_millis_seconds",
    "cma_sandbox_memory_mib_seconds",
    "cma_sandbox_disk_gib_seconds",
];

#[cfg_attr(verus_keep_ghost, verus_spec(code => ensures
    billing_metric_code_rule(resource, code)
))]
pub fn billing_metric_code(resource: BilledResource) -> &'static str {
    match resource {
        BilledResource::Cpu => METRICS[0],
        BilledResource::Memory => METRICS[1],
        BilledResource::Disk => METRICS[2],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BillingSlice {
    pub window: BillingDaySlice,
    pub charges: [Option<MetricCharge>; 3],
}

#[cfg_attr(verus_keep_ghost, verus_spec(slice =>
    requires from <= i64::MAX as u64,
    ensures billing_slice_rule(from, end, allocation, slice)
))]
pub fn billing_slice(
    from: u64,
    end: u64,
    allocation: &Allocation,
) -> Result<Option<BillingSlice>, UsageError> {
    let Some(window) = billing_day_slice(from, end) else {
        return Ok(None);
    };
    let quantities = allocation.usage(window.to - window.from)?;
    let charges = billing_metric_order(&quantities);
    Ok(Some(BillingSlice { window, charges }))
}

#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures
    billing_interval_error_rule(result, error)
))]
pub fn billing_interval_error(result: BillingInterval) -> Option<&'static str> {
    match result {
        BillingInterval::Admitted => None,
        BillingInterval::Inverted => Some("invalid_usage_interval"),
        BillingInterval::Overflow => Some("usage_overflow"),
        BillingInterval::QuantityMismatch => Some("usage_quantity_mismatch"),
    }
}
