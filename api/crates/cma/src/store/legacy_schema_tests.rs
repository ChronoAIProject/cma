//! Golden lock for the retired warm-pool namespaces in the sealed startup
//! schema. The expected values are the retired stores' declarations, written
//! out literally; the comparison is over the exact bytes the startup schema
//! digest hashes, so a reordered key or a changed literal type also fails.
use mongodb::bson::{doc, serialize_to_bson, serialize_to_vec, Bson, Document};

fn descriptor(collection: &str, indexes: Bson) -> Vec<u8> {
    serialize_to_vec(&doc! {"collection": collection, "indexes": indexes}).unwrap()
}

fn golden(indexes: Vec<Document>) -> Bson {
    Bson::Array(indexes.into_iter().map(Bson::Document).collect())
}

#[test]
fn retired_collection_names_are_unchanged() {
    assert_eq!(super::NATIVE_WARM_POOL_TARGETS, "native_warm_pool_targets");
    assert_eq!(super::WARM_SANDBOXES, "warm_sandboxes");
    assert_eq!(
        super::NATIVE_COLD_POOL_RETIREMENTS,
        "native_cold_pool_retirements"
    );
    assert_eq!(super::super::settings::SETTINGS, "platform_settings");
}

#[test]
fn native_warm_pool_target_indexes_are_byte_identical() {
    let declared = serialize_to_bson(&super::native_warm_pool_target_indexes()[..]).unwrap();
    let expected = golden(vec![doc! {
        "key": {"plan.deployment": 1, "plan.config_sha256": 1},
        "unique": true,
    }]);
    assert_eq!(
        descriptor(super::NATIVE_WARM_POOL_TARGETS, declared),
        descriptor("native_warm_pool_targets", expected),
    );
}

#[test]
fn warm_sandbox_indexes_are_byte_identical() {
    let declared = serialize_to_bson(&super::warm_sandbox_indexes()[..]).unwrap();
    let expected = golden(vec![
        doc! {"key": {"profile_id": 1, "state": 1, "_id": 1}},
        doc! {"key": {"state": 1, "check_after": 1, "lease_until": 1}},
        doc! {"key": {"retirement_settled": 1, "state": 1, "record.state": 1}},
        doc! {
            "key": {"retirement_settled": 1},
            "name": "retirement_settled_non_int_numeric",
            "partialFilterExpression": {"$or": [
                {"retirement_settled": {"$type": "long"}},
                {"retirement_settled": {"$type": "double"}},
                {"retirement_settled": {"$type": "decimal"}},
            ]},
        },
        doc! {
            "key": {"retirement_settled.0": 1},
            "partialFilterExpression": {"retirement_settled.0": {"$exists": true}},
        },
        doc! {
            "key": {"state.0": 1},
            "partialFilterExpression": {"state.0": {"$exists": true}},
        },
        doc! {
            "key": {"record.state.0": 1},
            "partialFilterExpression": {"record.state.0": {"$exists": true}},
        },
    ]);
    assert_eq!(
        descriptor(super::WARM_SANDBOXES, declared),
        descriptor("warm_sandboxes", expected),
    );
}
