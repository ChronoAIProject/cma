//! Scheduling metadata stays outside the immutable command record. A worker
//! must acquire it before provider IO and match it again on either outcome.
use layer2_core::ids::SandboxCommandId;
use mongodb::bson::{doc, Document};

pub mod rules;

use rules::{held_preparation, PreparationAuthority};

const LEASE_MS: i64 = 15_000;

// formal: no decision — Encode the fixed available-preparation query with MongoDB server time.
pub fn available() -> Document {
    doc! {
        "queued": true,
        "$or": [
            { "preparation": { "$exists": false } },
            { "$expr": { "$lte": ["$preparation.until", "$$NOW"] } },
        ],
    }
}

// formal: no decision — Encode the supplied literal attempt in the fixed server-time lease update.
pub fn lease(attempt: &str) -> Vec<Document> {
    vec![doc! { "$set": { "preparation": {
        "attempt": { "$literal": attempt },
        "until": { "$add": ["$$NOW", LEASE_MS] },
    } } }]
}

// formal: core — Bind the exact queued revision and optional preparation attempt. | BSON query | Emit the selected unreserved or live-holder predicate. | rules::held_preparation
pub fn held(id: &SandboxCommandId, attempt: Option<&str>) -> Document {
    let plan = held_preparation(id.as_str(), attempt);
    let mut filter =
        doc! { "_id": plan.command_id, "revision": plan.revision, "queued": plan.queued };
    match plan.authority {
        PreparationAuthority::LiveAttempt(attempt) => {
            filter.insert("preparation.attempt", attempt);
            filter.insert("$expr", doc! { "$gt": ["$preparation.until", "$$NOW"] });
        }
        PreparationAuthority::Unreserved => {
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
