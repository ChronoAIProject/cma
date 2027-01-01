//! Pass the configured provider and plan to the Usage payload constructor.

use crate::config::UsageBillingConfig;
use cma_usage::billing_payload::FrozenBatch;
use layer2_core::sandbox_usage::UsageEvent;

pub(super) use cma_usage::billing_payload::METRICS;

// formal: blocked — The HTTP URL type supplies the canonical configured provider text before Usage calls retained_billing_interval. | provider_payload_splits_midnight_and_preserves_exact_integer_quantities
pub(super) fn freeze(
    event: &UsageEvent,
    config: &UsageBillingConfig,
) -> Result<FrozenBatch, &'static str> {
    cma_usage::billing_payload::freeze(event, config.api_url.as_str(), &config.plan_code)
}
