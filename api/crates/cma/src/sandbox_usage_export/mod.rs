//! Evidence delivery has no funding, pricing or wallet prerequisite.
use cma_usage::allocated_transport as contract;
#[path = "producer_ports.rs"]
mod nyxid;
mod worker;

use crate::store::sandbox_usage_export::FrozenUsageEvent;
pub(crate) use cma_usage::export_transport::UsageTransport;
#[cfg(test)]
pub(crate) use contract::MissingRange;
pub(crate) use contract::{Cursor, Receipt, TransportError};
#[cfg(test)]
pub(crate) use worker::SweepCursor;
pub(crate) use worker::UsageExporter;

#[cfg(test)]
pub(crate) fn http_for_test(
    base: reqwest::Url,
    tokens: std::sync::Arc<dyn crate::producer_token::ProducerTokenProvider>,
) -> std::sync::Arc<dyn UsageTransport> {
    std::sync::Arc::new(nyxid::with_tokens(base, tokens).unwrap())
}
