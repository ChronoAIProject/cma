use cma_core_store::sandbox_transactions::stop_settlement_query::{
    settlement_predicate, StopWriteIdentity,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use mongodb::bson::doc;

#[test]
fn stop_filter_preserves_scope_and_the_live_server_clock() {
    let scope = || StopWriteIdentity {
        owner: "owner-1",
        workspace: "workspace-2",
        sandbox: "sandbox-3",
        worktree: "worktree-4",
    };
    let mut original = ActiveOpLease::successor(
        None,
        "stop-5".into(),
        MajorOpKind::StopAgent,
        "first".into(),
        10,
    )
    .unwrap();
    let mut successor = original.take_over("next".into(), 11).unwrap();
    original.deadline_at_ms = -17;
    successor.deadline_at_ms = -17;
    let mut expected = doc! {
        "owner": "owner-1",
        "workspace_id": "workspace-2",
        "sandbox_id": "sandbox-3",
        "worktree_id": "worktree-4",
        "revision": 13_i64,
        "op_lease.op_id": "stop-5",
        "op_lease.op_kind": "stop_agent",
        "op_lease.phase": "executing",
        "op_lease.owner_member": "first",
        "op_lease.admitted_fence": null,
        "op_lease.deadline_at_ms": -17_i64,
        "$expr": {"$and": [
            {"$eq": [{"$type": "$_id"}, "string"]},
            {"$eq": [{"$type": "$status"}, "string"]},
            {"$eq": [{"$type": "$owner"}, "string"]},
            {"$eq": [{"$type": "$workspace_id"}, "string"]},
            {"$eq": [{"$type": "$sandbox_id"}, "string"]},
            {"$eq": [{"$type": "$worktree_id"}, "string"]},
            {"$in": [{"$type": "$revision"}, ["int", "long"]]},
            {"$eq": [{"$type": "$op_lease"}, "object"]},
            {"$eq": [{"$type": "$op_lease.op_id"}, "string"]},
            {"$eq": [{"$type": "$op_lease.op_kind"}, "string"]},
            {"$eq": [{"$type": "$op_lease.phase"}, "string"]},
            {"$eq": [{"$type": "$op_lease.owner_member"}, "string"]},
            {"$in": [{"$type": "$op_lease.admitted_fence"}, ["missing", "null", "int", "long"]]},
            {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["int", "long"]]},
            {"$in": [{"$type": "$op_lease.deadline_at_ms"}, ["int", "long"]]},
            {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        ]},
    };
    assert_eq!(
        settlement_predicate(scope(), 13, &original).unwrap(),
        expected
    );
    expected.insert("op_lease.owner_member", "next");
    expected.insert("op_lease.admitted_fence", 1_i64);
    assert_eq!(
        settlement_predicate(scope(), 13, &successor).unwrap(),
        expected
    );
}
