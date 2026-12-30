use cma_core_store::sandbox_control_storage::preparation::held;
use layer2_core::ids::SandboxCommandId;
use mongodb::bson::doc;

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
