//! Gate pending Launch Home reconciliation on the reviewed reservation index.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

use mongodb::bson::{doc, Document};

use crate::pending_home_readiness_rules::{
    pending_home_activation, pending_home_index_comparison, pending_home_inspected_indexes,
    PendingHomeIndexInspection, PendingHomeReadinessError,
};

pub const INDEX: &str = "sandbox_admissions_reserved_launch_homes";

// formal: no decision — Construct the fixed reservation selector.
pub fn reserved_filter() -> Document {
    doc! {"_id.scope": "launch_home_capacity", "state": "reserved"}
}

// formal: no decision — Construct the fixed index definition with the shared reservation selector.
pub fn index_definition() -> Document {
    doc! {"name": INDEX, "key": {"state": 1, "_id": 1},
    "partialFilterExpression": reserved_filter()}
}

/// Inspect the index only while recovery is enabled and capacity is active.
// formal: blocked — Load the capacity flag and await MongoDB index inspection | blocked | pending_home_activation, pending_home_inspected_indexes and pending_home_index_comparison | pending_home_readiness_observes_activation_and_exact_index
pub async fn readiness<E>(
    enabled: bool,
    activation: &AtomicBool,
    inspect_indexes: impl Future<Output = Result<Option<Vec<Document>>, PendingHomeIndexInspection>>,
    compare_indexes: impl FnOnce(&[Document], &Document) -> Result<Vec<Document>, E>,
) -> Result<(), PendingHomeReadinessError> {
    pending_home_activation(enabled.then(|| activation.load(Ordering::Relaxed)))?;
    let indexes = pending_home_inspected_indexes(inspect_indexes.await)?;
    pending_home_index_comparison(
        compare_indexes(&indexes, &index_definition()).map(|missing| missing.len()),
    )
}
