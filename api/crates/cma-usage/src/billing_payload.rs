//! Frozen provider requests derived from immutable allocated usage events.

use crate::{
    billing_amount_rules::{
        billing_interval_error, billing_metric_code, billing_provider_limit, billing_slice,
        retained_billing_interval,
    },
    sandbox_usage::UsageEvent,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub use crate::billing_amount_rules::METRICS;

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

// formal: core — Build the immutable provider JSON from the admitted usage interval and ordered charges. | billing_amount_rules::retained_billing_interval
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
    let interval = retained_billing_interval(
        event.started_at,
        event.ended_at,
        &event.allocation,
        &event.quantity,
    );
    if let Some(error) = billing_interval_error(interval) {
        return Err(error);
    }

    let mut start = event.started_at;
    // Calendar billing places each half-open slice at its last second.
    while let Some(slice) =
        billing_slice(start, event.ended_at, &event.allocation).map_err(|_| "usage_overflow")?
    {
        let end = slice.window.to;
        for charge in slice.charges.into_iter().flatten() {
            let code = billing_metric_code(charge.resource);
            batch.events.push(json!({
                "transaction_id": format!("{}:{start}:{code}", event.transaction_id()),
                "external_subscription_id": subscription, "code": code, "timestamp": slice.window.timestamp,
                "properties": { "quantity": charge.amount.to_string(), "sandbox_id": event.sandbox_id.as_str(),
                    "service_code": "cma-sandbox", "interval_started_at": start, "interval_ended_at": end },
            }));
        }
        if !billing_provider_limit(batch.events.len()) {
            return Err("usage_interval_requires_manual_backfill");
        }
        start = end;
    }
    Ok(batch)
}
