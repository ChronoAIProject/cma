//! Evidence delivery has no funding, pricing or wallet prerequisite.
use cma_usage::allocated_transport as contract;
#[path = "producer_ports.rs"]
mod nyxid;
#[path = "worker_ports.rs"]
mod worker_ports;

pub(crate) use cma_usage::export_transport::UsageTransport;
#[cfg(test)]
pub(crate) use contract::MissingRange;
pub(crate) use contract::{Cursor, Receipt, TransportError};
#[cfg(test)]
pub(crate) use cma_usage::export_worker::SweepCursor;
pub(crate) use nyxid::producer_tokens;
pub(crate) use worker_ports::{configured_exporter, UsageExporter};
#[cfg(test)]
pub(crate) use worker_ports::new_exporter;

#[cfg(test)]
pub(crate) fn http_for_test(
    base: reqwest::Url,
    tokens: std::sync::Arc<dyn crate::producer_token::ProducerTokenProvider>,
) -> std::sync::Arc<dyn UsageTransport> {
    std::sync::Arc::new(nyxid::with_tokens(base, tokens).unwrap())
}
