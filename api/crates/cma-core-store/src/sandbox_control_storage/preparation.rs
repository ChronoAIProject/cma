//! Scheduling metadata stays outside the immutable command record. A worker
//! must acquire it before provider IO and match it again on either outcome.
use layer2_core::ids::SandboxCommandId;
use mongodb::bson::{doc, Document};

const LEASE_MS: i64 = 15_000;

pub(super) fn available() -> Document {
    doc! {
        "queued": true,
        "$or": [
            { "preparation": { "$exists": false } },
            { "$expr": { "$lte": ["$preparation.until", "$$NOW"] } },
        ],
    }
}

pub(super) fn lease(attempt: &str) -> Vec<Document> {
    vec![doc! { "$set": { "preparation": {
        "attempt": { "$literal": attempt },
        "until": { "$add": ["$$NOW", LEASE_MS] },
    } } }]
}

pub(super) fn held(id: &SandboxCommandId, attempt: Option<&str>) -> Document {
    let mut filter = doc! { "_id": id.as_str(), "revision": 1_i64, "queued": true };
    match attempt {
        Some(attempt) => {
            filter.insert("preparation.attempt", attempt);
            filter.insert("$expr", doc! { "$gt": ["$preparation.until", "$$NOW"] });
        }
        None => {
            filter.insert("preparation", doc! { "$exists": false });
        }
    }
    filter
}
