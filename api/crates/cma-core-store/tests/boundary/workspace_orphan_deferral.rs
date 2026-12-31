use cma_core_store::workspace_orphan_deferral::{
    deferral_custody, orphan_retry_at,
    rules::{orphan_next_revision, orphan_parent, OrphanParent},
};
use mongodb::bson::doc;

#[test]
fn orphan_deferral_keeps_its_parent_gate_and_server_clock() {
    assert_eq!(orphan_parent("owner", None), OrphanParent::Missing);
    assert_eq!(
        orphan_parent("owner", Some("other")),
        OrphanParent::ForeignOwner
    );
    assert_eq!(orphan_parent("owner", Some("owner")), OrphanParent::Present);
    assert_eq!(orphan_next_revision(7), Some(8));
    assert_eq!(orphan_next_revision(i64::MAX - 1), Some(i64::MAX));
    assert_eq!(orphan_next_revision(i64::MAX), None);
    assert_eq!(
        orphan_retry_at(),
        doc! {"$dateToString": {
            "date": {"$dateAdd": {"startDate": "$$NOW", "unit": "second", "amount": 30_i64}},
            "format": "%Y-%m-%dT%H:%M:%SZ", "timezone": "UTC",
        }}
    );
}

#[test]
fn a_deferral_keeps_the_observed_operation() {
    let cleanups = doc! {
        "channel_reuse_cleanup_execution": {"$exists": false},
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
    };
    assert_eq!(
        deferral_custody(None),
        (doc! {"op_lease": {"$exists": false}}, cleanups.clone())
    );
    let lease = doc! {"op_id": "op_a", "op_kind": "create_workspace"};
    assert_eq!(
        deferral_custody(Some(&lease)),
        (
            doc! {
                "op_lease": lease.clone(),
                "$expr": {"$and": [
                    {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["int", "long"]]},
                    {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                    {"$or": [
                        {"$and": [
                            {"$eq": ["$status", "preparing"]},
                            {"$eq": ["$op_lease.op_kind", "create_workspace"]},
                        ]},
                        {"$and": [
                            {"$eq": ["$status", "removing"]},
                            {"$eq": ["$op_lease.op_kind", "remove_workspace"]},
                        ]},
                    ]},
                ]},
            },
            cleanups,
        )
    );
}
