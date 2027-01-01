//! Disposable daily/hourly projections; the allocated ledger remains authoritative.
#[cfg(test)]
mod materialize {
    pub(super) use cma_usage::allocation_buckets::build_covered;

    pub(super) fn build(
        state: &super::SandboxUsage,
        events: &[layer2_core::sandbox_usage::UsageEvent],
        range: super::Range,
    ) -> super::Result<super::DayBucket> {
        build_covered(state, events, range, range.to)
    }
}
#[path = "publication_ports.rs"]
mod publication;
#[path = "range_ports.rs"]
mod reads;
#[path = "schema_ports.rs"]
mod schema;
#[path = "worker_ports.rs"]
mod worker;
pub(crate) use cma_usage::allocation_bucket_schema_plan::Lane;

use super::usage_reports::{ReportingStore, CONTROL};
pub(crate) use cma_usage::allocation_buckets::COLLECTION;
use cma_usage::allocation_buckets::DayBucket;
#[cfg(test)]
use cma_usage::allocation_buckets::{DAY, HOUR};
use layer2_core::{
    sandbox_metrics::{MetricsError, Range, Result},
    sandbox_usage::SandboxUsage,
};
use mongodb::bson::{doc, Document};
#[cfg(test)]
use layer2_core::sandbox_metrics::allocation;

#[cfg(test)]
use layer2_core::sandbox_usage::Allocation;

// Fixed outcomes only: driver errors can include collection filters or identities.
fn unavailable(_: impl std::fmt::Display) -> MetricsError {
    MetricsError::Unavailable
}

#[cfg(test)]
mod read_fixture;
#[cfg(test)]
mod tests;
