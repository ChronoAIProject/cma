//! Scheduling metadata stays outside the immutable command record. A worker
//! must acquire it before provider IO and match it again on either outcome.
use layer2_core::ids::SandboxCommandId;
use mongodb::bson::{doc, Document};

const LEASE_MS: i64 = 15_000;

// formal: blocked — Construct the original readiness predicate using the server clock. | BSON query | preparation_preserves_server_time_and_attempt_binding
pub fn available() -> Document {
    doc! {
        "queued": true,
        "$or": [
            { "preparation": { "$exists": false } },
            { "$expr": { "$lte": ["$preparation.until", "$$NOW"] } },
        ],
    }
}

// formal: blocked — Encode the original literal attempt and server-time lease. | BSON update pipeline | preparation_preserves_server_time_and_attempt_binding
pub fn lease(attempt: &str) -> Vec<Document> {
    vec![doc! { "$set": { "preparation": {
        "attempt": { "$literal": attempt },
        "until": { "$add": ["$$NOW", LEASE_MS] },
    } } }]
}

// formal: blocked — Bind the queued revision and existing preparation attempt. | BSON query | preparation_preserves_server_time_and_attempt_binding
pub fn held(id: &SandboxCommandId, attempt: Option<&str>) -> Document {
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

#[cfg(test)]
#[test]
fn preparation_preserves_server_time_and_attempt_binding() {
    let command = SandboxCommandId("command-a".into());
    assert_eq!(
        available(),
        doc! {
            "queued": true,
            "$or": [
                {"preparation": {"$exists": false}},
                {"$expr": {"$lte": ["$preparation.until", "$$NOW"]}},
            ],
        },
    );
    assert_eq!(
        lease("$worker"),
        vec![doc! {"$set": {"preparation": {
            "attempt": {"$literal": "$worker"},
            "until": {"$add": ["$$NOW", 15_000_i64]},
        }}}],
    );
    assert_eq!(
        held(&command, Some("$worker")),
        doc! {
            "_id": "command-a", "revision": 1_i64, "queued": true,
            "preparation.attempt": "$worker",
            "$expr": {"$gt": ["$preparation.until", "$$NOW"]},
        },
    );
    assert_eq!(
        held(&command, None),
        doc! {
            "_id": "command-a", "revision": 1_i64, "queued": true,
            "preparation": {"$exists": false},
        },
    );
}
