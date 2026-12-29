pub(super) use cma_kit_http::lease::LeaseTable;
use cma_kit_http::lease::{Charge, LeaseEvent};
use layer2_core::StoreError;

#[async_trait::async_trait]
impl Charge for crate::store::request_limits::MongoRequestLimits {
    type Error = StoreError;

    async fn charge(&self, key: &str, limit: u32, tokens: u32) -> Result<Option<u64>, StoreError> {
        self.charge_prepaid(key, limit, tokens).await
    }
}

pub(super) fn observe(event: LeaseEvent) {
    match event {
        LeaseEvent::Discarded(remaining) => {
            metrics::counter!("cma_rate_default_lease_discarded_total").increment(remaining);
        }
        LeaseEvent::Charged => record("charged"),
        LeaseEvent::Leased => record("leased"),
        LeaseEvent::Refused => record("refused"),
        LeaseEvent::Unavailable => record("unavailable"),
    }
}

pub(super) fn record(source: &'static str) {
    metrics::counter!("cma_rate_default_decisions_total", "source" => source).increment(1);
}

#[cfg(test)]
use cma_kit_http::lease::Refusal;
#[cfg(test)]
use std::sync::{Arc, Mutex};
#[cfg(test)]
mod mongo_tests;
