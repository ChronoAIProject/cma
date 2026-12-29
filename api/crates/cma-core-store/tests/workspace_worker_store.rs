use cma_core_store::workspace_worker_store::{
    due_lease_filter, lease_fences, numbered_lease_documents, numbered_lease_projection,
    LeaseFences,
};
use mongodb::bson::doc;

#[test]
fn workspace_lease_fence_uses_the_exact_signed_predecessor() {
    assert_eq!(
        lease_fences(0),
        Some(LeaseFences {
            staged: 0,
            previous: -1,
        })
    );
    assert_eq!(
        lease_fences(i64::MAX as u64),
        Some(LeaseFences {
            staged: i64::MAX,
            previous: i64::MAX - 1,
        })
    );
    assert_eq!(lease_fences(i64::MAX as u64 + 1), None);
}

#[test]
fn workspace_numbered_lease_projection_binds_the_prior_fence_and_server_time() {
    let binding = doc! {"$eq": ["$op_lease.op_id", "$workspace_operation_claim.op_id"]};
    let actual = numbered_lease_projection(binding, lease_fences(12).unwrap());
    let expected = doc! {
        "op_lease": 1,
        "workspace_operation_claim": 1,
        "workspace_effect_target": 1,
        "claim_time_ms": {"$toLong": "$$NOW"},
        "incumbent_matches_claim": {"$and": [
            {"$eq": ["$op_lease.op_id", "$workspace_operation_claim.op_id"]},
            {"$eq": ["$workspace_operation_claim.work_fence", 11_i64]},
        ]},
    };
    assert_eq!(actual.to_vec().unwrap(), expected.to_vec().unwrap());
}

#[test]
fn workspace_numbered_lease_update_keeps_the_binding_and_expiry_mirrors() {
    let retained = doc! {
        "op_id": "workspace:wsp_fixture:create",
        "op_kind": "create_workspace",
        "op_fence": 5_i64,
        "owner_member": "member-fixture",
        "lease_until_ms": 11_000_i64,
        "deadline_at_ms": 20_000_i64,
    };
    let expires_at = "1970-01-01T00:00:11Z";
    let (operation, update) = numbered_lease_documents(retained.clone(), 8, 2, expires_at);
    assert_eq!(operation.to_vec().unwrap(), retained.to_vec().unwrap());
    assert_eq!(
        update.to_vec().unwrap(),
        doc! {
            "$set": {
                "workspace_operation_claim": {
                    "op_id": "workspace:wsp_fixture:create",
                    "op_kind": "create_workspace",
                    "op_fence": 5_i64,
                    "owner_member": "member-fixture",
                    "deadline_at_ms": 20_000_i64,
                    "work_fence": 8_i64,
                    "originating_fence": 2_i64,
                },
                "work_lease_expires_at": "1970-01-01T00:00:11Z",
                "record.work.lease.expires_at": "1970-01-01T00:00:11Z",
            }
        }
        .to_vec()
        .unwrap()
    );
}

#[test]
fn workspace_discovery_keeps_the_exact_due_and_first_preparation_filter() {
    use mongodb::bson::Bson;
    let expected = doc! {
        "document_schema_version": 7_i64,
        "shard_id": {"$in": [2_i32, 9_i32]},
        "work_pending": true,
        "work_ready_at": {"$lte": "now"},
        "$and": [
            {"$or": [
                {"work_lease_expires_at": Bson::Null},
                {"work_lease_expires_at": {"$lte": "now"}},
            ]},
            {"$or": [
                {"status": "preparing", "op_lease.op_kind": "create_workspace"},
                {"status": "removing", "op_lease.op_kind": "remove_workspace"},
                {
                    "op_lease": {"$exists": false},
                    "status": "preparing",
                    "record.work.lease": Bson::Null,
                    "record.work.next_fence": 1_i64,
                    "record.work.attempts": 0_i64,
                    "record.work.prepare_recovery": Bson::Null,
                    "record.resolved_commit": Bson::Null,
                },
            ]},
        ],
    };
    let actual = due_lease_filter(7, vec![2, 9], "now");
    assert_eq!(actual.to_vec().unwrap(), expected.to_vec().unwrap());
}
