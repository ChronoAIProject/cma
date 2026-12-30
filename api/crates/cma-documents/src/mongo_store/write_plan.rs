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
