use cma_core_store::sandbox_control_storage::preparation::{
    available, claim_filter, held, lease, release_update, rules::preparation_renewal,
};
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
fn claim_keeps_the_available_predicate_and_exact_command() {
    let id = SandboxCommandId("command-b".into());
    assert_eq!(
        claim_filter(&id),
        doc! {
            "queued": true,
            "$or": [
                {"preparation": {"$exists": false}},
                {"$expr": {"$lte": ["$preparation.until", "$$NOW"]}},
            ],
            "_id": "command-b",
            "revision": 1_i64,
        }
    );
}

#[test]
fn renewal_requires_one_match() {
    assert!(!preparation_renewal(0));
    assert!(preparation_renewal(1));
    assert!(!preparation_renewal(2));
    assert!(!preparation_renewal(u64::MAX));
}

#[test]
fn release_unsets_just_the_preparation() {
    assert_eq!(release_update(), doc! { "$unset": { "preparation": "" } });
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
