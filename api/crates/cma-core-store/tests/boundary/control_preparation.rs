use cma_core_store::sandbox_control_storage::preparation::{available, held, lease};
use layer2_core::ids::SandboxCommandId;
use mongodb::bson::doc;

#[test]
fn availability_includes_the_exact_server_expiry() {
    assert_eq!(
        available(),
        doc! {
            "queued": true,
            "$or": [
                {"preparation": {"$exists": false}},
                {"$expr": {"$lte": ["$preparation.until", "$$NOW"]}},
            ],
        }
    );
}

#[test]
fn lease_writes_the_literal_attempt_and_original_duration() {
    for holder in ["$worker", ""] {
        assert_eq!(
            lease(holder),
            vec![doc! {"$set": {"preparation": {
                "attempt": {"$literal": holder},
                "until": {"$add": ["$$NOW", 15_000_i64]},
            }}}]
        );
    }
}

#[test]
fn preserves_the_literal_holder_and_held_revision() {
    let id = SandboxCommandId("command-a".into());
    assert_eq!(
        held(&id, Some("$worker")),
        doc! {
            "_id": "command-a", "revision": 1_i64, "queued": true,
            "preparation.attempt": "$worker",
            "$expr": {"$gt": ["$preparation.until", "$$NOW"]},
        }
    );
    assert_eq!(
        held(&id, Some("")),
        doc! {
            "_id": "command-a", "revision": 1_i64, "queued": true,
            "preparation.attempt": "",
            "$expr": {"$gt": ["$preparation.until", "$$NOW"]},
        }
    );
    assert_eq!(
        held(&id, None),
        doc! {
            "_id": "command-a", "revision": 1_i64, "queued": true,
            "preparation": {"$exists": false},
        }
    );
}
