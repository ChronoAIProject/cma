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
mod publication;
#[path = "range_ports.rs"]
mod reads;
#[path = "schema_ports.rs"]
mod schema;
mod worker;
pub(crate) use cma_usage::allocation_bucket_schema_plan::Lane;

use super::usage_reports::{ReportingStore, CONTROL, DB_DEADLINE};
pub(crate) use cma_usage::allocation_buckets::COLLECTION;
use cma_usage::allocation_buckets::{DayBucket, DAY, HOUR};
use layer2_core::{
    sandbox_metrics::{allocation, MetricsError, Range, Result},
    sandbox_usage::SandboxUsage,
};
use mongodb::bson::{doc, Document};
use serde::{Deserialize, Serialize};

#[cfg(test)]
use layer2_core::sandbox_usage::Allocation;

// Fixed outcomes only: driver errors can include collection filters or identities.
fn unavailable(_: impl std::fmt::Display) -> MetricsError {
    MetricsError::Unavailable
}

fn encode<T: Serialize>(value: &T) -> Result<mongodb::bson::Bson> {
    mongodb::bson::serialize_to_bson(value).map_err(unavailable)
}

fn decode<T: serde::de::DeserializeOwned>(document: &Document) -> Result<T> {
    if document.get_i64("document_schema_version").ok() != Some(1) {
        return Err(MetricsError::Unavailable);
    }
    mongodb::bson::deserialize_from_bson(
        document
            .get("record")
            .cloned()
            .ok_or(MetricsError::Unavailable)?,
    )
    .map_err(unavailable)
}

#[cfg(test)]
mod read_fixture;
#[cfg(test)]
mod tests;
