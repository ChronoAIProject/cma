//! Bind Usage rollups to the application reporting timer and startup indexes.
use super::usage_reports::{unavailable, ReportingStore};
use cma_usage::usage_rollups::INDEX_KEYS;
use layer2_core::{
    sandbox_metrics::{allocation, Range, Result},
    sandbox_usage::SandboxUsage,
};
use mongodb::{bson::Bson, ClientSession, Database};
use std::collections::BTreeMap;

#[path = "cold_range_ports.rs"]
mod cold_range;
#[path = "source_ports.rs"]
mod source;
pub(crate) use cma_usage::usage_rollups::COLLECTION;
pub(crate) use source::AllocationDelta;

// formal: blocked — Project the fixed Usage index into the existing MongoDB startup path. | dense_history_batches_preserve_exact_allocation_with_fewer_round_trips
pub(super) async fn prepare_schema(db: &Database) -> Result<()> {
    let keys = INDEX_KEYS
        .into_iter()
        .map(|(field, order)| (field.to_owned(), Bson::Int32(order)))
        .collect();
    ReportingStore::index(db, COLLECTION, keys, true, false).await
}

impl ReportingStore {
    // formal: blocked — Supply the existing MongoDB session and circuit timer to Usage's allocation_rollup_raw_source rule. | dense_history_batches_preserve_exact_allocation_with_fewer_round_trips
    pub(crate) async fn allocation_periods(
        &self,
        session: &mut ClientSession,
        states: &[SandboxUsage],
        range: Range,
    ) -> Result<BTreeMap<String, allocation::Projection>> {
        self.allocation_ledger_source()
            .allocation_periods(session, states, range, || {
                self.time_read("allocation_rollups")
            })
            .await
    }
}
