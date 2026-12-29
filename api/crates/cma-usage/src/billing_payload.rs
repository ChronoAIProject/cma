//! Immutable payloads for the existing billing export.
use crate::sandbox_usage::UsageEvent;
use interval::{interval_elapsed, provider_count_allows, seconds_until_midnight};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("billing_payload_spec.rs");

pub const METRICS: [&str; 3] = [
    "cma_sandbox_cpu_millis_seconds",
    "cma_sandbox_memory_mib_seconds",
    "cma_sandbox_disk_gib_seconds",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenBatch {
    pub version: u8,
    pub api_url: String,
    pub plan_code: String,
    pub owner: String,
    pub external_subscription_id: String,
    pub events: Vec<Value>,
}

// formal: open — Serde JSON constructs the provider events. Interval length, day split and count have proved helpers. The payload projection and quantity/refusal sequence need their own contract. | frozen_billing_payload_keeps_midnight_ids_and_exact_limits
pub fn freeze(
    event: &UsageEvent,
    api_url: &str,
    plan_code: &str,
) -> Result<FrozenBatch, &'static str> {
    let subscription = format!("{}:{}", event.owner.as_str(), plan_code);
    let mut batch = FrozenBatch {
        version: 1,
        api_url: api_url.to_owned(),
        plan_code: plan_code.to_owned(),
        owner: event.owner.to_string(),
        external_subscription_id: subscription.clone(),
        events: Vec::new(),
    };
    let elapsed =
        interval_elapsed(event.started_at, event.ended_at).ok_or("invalid_usage_interval")?;
    if event
        .allocation
        .usage(elapsed)
        .map_err(|_| "usage_overflow")?
        != event.quantity
    {
        return Err("usage_quantity_mismatch");
    }
    let mut start = event.started_at;
    // Calendar billing uses UTC day boundaries. Splitting prevents a midnight
    // checkpoint assigning yesterday's resource-time to today's invoice period.
    while start < event.ended_at {
        let end = event.ended_at.min(start + seconds_until_midnight(start));
        let quantity = event
            .allocation
            .usage(end - start)
            .map_err(|_| "usage_overflow")?;
        for (code, amount) in METRICS.into_iter().zip([
            quantity.cpu_millis_seconds,
            quantity.memory_mib_seconds,
            quantity.disk_gib_seconds,
        ]) {
            if amount == 0 {
                continue;
            }
            batch.events.push(json!({
                "transaction_id": format!("{}:{start}:{code}", event.transaction_id()),
                "external_subscription_id": subscription, "code": code, "timestamp": end - 1,
                "properties": { "quantity": amount.to_string(), "sandbox_id": event.sandbox_id.as_str(),
                    "service_code": "cma-sandbox", "interval_started_at": start, "interval_ended_at": end },
            }));
        }
        if !provider_count_allows(batch.events.len()) {
            return Err("usage_interval_requires_manual_backfill");
        }
        start = end;
    }
    Ok(batch)
}

pub(crate) mod interval {
    use super::*;
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interval_elapsed_rule(start, end, result)))]
    pub fn interval_elapsed(start: u64, end: u64) -> Option<u64> {
        end.checked_sub(start)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures midnight_distance_rule(start, result)))]
    pub fn seconds_until_midnight(start: u64) -> u64 {
        #[cfg(verus_keep_ghost)]
        proof! {
            reaches_next_midnight(start as int);
        }
        86_400 - start % 86_400
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_count_rule(count, result)))]
    pub fn provider_count_allows(count: usize) -> bool {
        count <= 1_000
    }
}
