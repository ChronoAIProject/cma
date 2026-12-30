//! BSON rendering for proved document writes.

use crate::rules::mongo_write::{DocumentCas, OwnerFence};
use mongodb::bson::{doc, Document};

// formal: blocked — The BSON doc macro renders the exact document_cas fields without changing them.
pub(super) fn document_filter(plan: DocumentCas<'_>) -> Document {
    doc! {"_id": plan.document, "owner_subject": plan.owner, "revision": plan.expected_revision}
}

// formal: blocked — BSON rendering consumes the owner_fence plan, including both optional predicates.
pub(super) fn owner_update(plan: OwnerFence<'_>) -> (Document, Document) {
    let mut filter = doc! {"_id": super::quota::owner_id(plan.owner_hash)};
    if let Some(schema) = plan.schema {
        filter.insert("document_schema_version", schema);
    }
    filter.insert("kind", "owner");
    if let Some(fence) = plan.expected_fence {
        filter.insert("fence", fence);
    }
    (filter, doc! {"$inc": {"fence": plan.increment}})
}

// formal: blocked — The BSON doc macro renders the ready_binding selector including its optional generation predicate.
pub(super) fn ready_filter(plan: crate::rules::mongo_query::ReadyBinding<'_>) -> Document {
    let mut filter = doc! { "_id": plan.id, "phase": plan.phase };
    match plan.expected_generations {
        Some(enabled) => {
            filter.insert("source_generations", enabled);
            filter.insert("activation_id", plan.activation);
            filter.insert("inventory_sha256", plan.inventory);
            filter.insert("storage_namespace_sha256", plan.namespace);
        }
        None => {
            filter.insert("storage_namespace_sha256", plan.namespace);
            filter.insert("activation_id", plan.activation);
            filter.insert("inventory_sha256", plan.inventory);
        }
    }
    filter.insert(
        "storage_namespace_bound_at",
        mongodb::bson::DateTime::from_millis(plan.bound_at_millis),
    );
    filter
}
