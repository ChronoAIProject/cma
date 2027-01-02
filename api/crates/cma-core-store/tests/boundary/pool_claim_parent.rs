use cma_core_store::create_rollback::pool_claim_parent::rules::{
    rollback_parent_write, unsent_claim_write,
};
use cma_core_store::{
    create_rollback::{
        pool_claim_parent::{
            prepare_pool_rollback_parent, PoolRollbackFenceWrite, PreparePoolRollbackParentError,
        },
        V2ClaimGuardRecord,
    },
    CoreStore,
};
use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget};
use layer2_core::SandboxId;
use mongodb::{
    bson::{deserialize_from_document, doc, Document},
    Client, ClientSession, Collection,
};

pub(super) fn context() -> OperationContext {
    OperationContext {
        sandbox_id: SandboxId("sbx-parent".into()),
        resource: OperationResource::Sandbox,
        lease: deserialize_from_document(doc! {
            "op_id": "create-parent",
            "op_kind": "provision_sandbox",
            "op_fence": 8_i64,
            "owner_member": "member-a",
            "lease_until_ms": 100_i64,
            "deadline_at_ms": 200_i64,
            "phase": "executing",
        })
        .unwrap(),
        owner_epoch: 9,
        runtime_generation: 7,
        attempt: 3,
        quiescence_target: QuiescenceTarget::AgentSlot {
            runtime_id: "runtime-a".into(),
            boot_id: "boot-a".into(),
            slot: "slot-a".into(),
            authority_fence: 6,
        },
    }
}

fn claim_guard() -> V2ClaimGuardRecord {
    V2ClaimGuardRecord {
        debt_key: "debt-a".into(),
        claim_key: "claim-key-a".into(),
        claim_name: "claim-a".into(),
        pool_id: "pool-a".into(),
        op_id: "create-parent".into(),
        origin_fence: 6,
        runtime_generation: 7,
    }
}

struct InspectRollbackWrite {
    session_id: Document,
    applied: bool,
}

#[async_trait::async_trait]
impl PoolRollbackFenceWrite for InspectRollbackWrite {
    type Error = std::convert::Infallible;

    async fn apply(
        &self,
        rows: &Collection<Document>,
        session: &mut ClientSession,
        sandbox_id: &str,
        fence: u64,
        status: &str,
        predicate: Document,
        mutation: Document,
    ) -> Result<bool, Self::Error> {
        assert_eq!(rows.name(), "sandboxes");
        assert_eq!(session.id(), &self.session_id);
        assert_eq!(
            (sandbox_id, fence, status),
            ("sbx-parent", 8, "provisioning")
        );
        assert_eq!(
            predicate,
            doc! { "$and": [
                {
                    "_id": "sbx-parent",
                    "shard_id": 90_i32,
                    "status": "provisioning",
                    "op_lease.op_id": "create-parent",
                    "op_lease.op_kind": "provision_sandbox",
                    "op_lease.op_fence": 8_i64,
                    "op_lease.deadline_at_ms": 200_i64,
                    "op_lease.owner_member": "member-a",
                    "op_lease.phase": "fencing_rollback",
                    "owner_epoch": 9_i64,
                    "runtime_generation": 7_i64,
                    "op_quiescence_target": {
                        "kind": "agent_slot", "runtime_id": "runtime-a",
                        "boot_id": "boot-a", "slot": "slot-a", "authority_fence": 6_i64,
                    },
                    "op_attempt": { "$eq": 3_i64 },
                    "$expr": { "$and": [
                        { "$eq": [{ "$type": "$op_lease" }, "object"] },
                        { "$eq": [{ "$type": "$op_quiescence_target" }, "object"] },
                        { "$in": [{ "$type": "$op_attempt" }, ["int", "long"]] },
                        { "$eq": [{ "$type": "$status" }, "string"] },
                        { "$eq": [{ "$type": "$op_lease.op_id" }, "string"] },
                        { "$eq": [{ "$type": "$op_lease.op_kind" }, "string"] },
                        { "$eq": [{ "$type": "$op_lease.owner_member" }, "string"] },
                        { "$eq": [{ "$type": "$op_lease.phase" }, "string"] },
                        { "$in": [{ "$type": "$shard_id" }, ["int", "long"]] },
                        { "$in": [{ "$type": "$op_lease.op_fence" }, ["int", "long"]] },
                        { "$in": [{ "$type": "$op_lease.deadline_at_ms" }, ["int", "long"]] },
                        { "$in": [{ "$type": "$op_lease.lease_until_ms" }, ["int", "long"]] },
                        { "$in": [{ "$type": "$runtime_generation" }, ["int", "long"]] },
                        { "$in": [{ "$type": "$owner_epoch" }, ["int", "long"]] },
                        { "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }] },
                    ] },
                },
                {
                    "warm_pool_v2_detached_authority": { "$exists": false },
                    "$expr": { "$or": [
                        { "$eq": [{ "$type": "$warm_pool_v2_claim_guard" }, "missing"] },
                        { "$eq": ["$warm_pool_v2_claim_guard", { "$literal": {
                            "debt_key": "debt-a", "claim_key": "claim-key-a",
                            "claim_name": "claim-a", "pool_id": "pool-a",
                            "op_id": "create-parent", "origin_fence": 6_i64,
                            "runtime_generation": 7_i64,
                        } }] },
                    ] },
                },
            ] },
        );
        assert_eq!(
            mutation,
            doc! { "$set": { "warm_pool_v2_claim_guard_fenced_at_ms": 12_i64 } },
        );
        Ok(self.applied)
    }
}

#[tokio::test]
async fn rollback_preparation_preserves_selector_and_guard() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let store = CoreStore::new(client.database("rollback_parent_fixture"));
    let mut session = client.start_session().await.unwrap();
    let prepared = prepare_pool_rollback_parent(&context(), &claim_guard()).unwrap();
    for applied in [false, true] {
        let write = InspectRollbackWrite {
            session_id: session.id().clone(),
            applied,
        };
        assert_eq!(
            store
                .fence_pool_rollback_parent(&mut session, &prepared, 12, &write)
                .await,
            Ok(applied),
        );
    }
}

#[test]
fn rollback_preparation_refuses_phase_before_guard_encoding() {
    let mut context = context();
    let mut guard = claim_guard();
    guard.origin_fence = u64::MAX;
    context.resource = OperationResource::Agent("agt-other".into());
    assert!(matches!(
        prepare_pool_rollback_parent(&context, &guard),
        Err(PreparePoolRollbackParentError::PhaseFilter),
    ));
    context.resource = OperationResource::Sandbox;
    assert!(matches!(
        prepare_pool_rollback_parent(&context, &guard),
        Err(PreparePoolRollbackParentError::GuardEncoding),
    ));
}

#[test]
fn rollback_parent_requires_matching_guard_or_missing() {
    let phase = doc! {"op_lease.phase": "fencing_rollback"};
    let guard = doc! {"claim_key": "claim"};
    let plan = rollback_parent_write("sbx", 8, &phase, &guard, 12);
    assert_eq!(
        (plan.sandbox_id, plan.fence, plan.status),
        ("sbx", 8, "provisioning")
    );
    assert_eq!(
        plan.predicate(),
        doc! {"$and": [
            {"op_lease.phase": "fencing_rollback"},
            {"warm_pool_v2_detached_authority": {"$exists": false}, "$expr": {
                "$or": [
                    {"$eq": [{"$type": "$warm_pool_v2_claim_guard"}, "missing"]},
                    {"$eq": ["$warm_pool_v2_claim_guard", {"$literal": {"claim_key": "claim"}}]},
                ]
            }},
        ]},
    );
    assert_eq!(
        plan.update(),
        doc! {"$set": {"warm_pool_v2_claim_guard_fenced_at_ms": 12_i64}}
    );
}

#[test]
fn unsent_parent_requires_absent_post_and_nonexecuting_phase() {
    let plan = unsent_claim_write("sbx", -1);
    assert_eq!(
        plan.predicate(),
        doc! {
            "_id": "sbx",
            "op_create_provider_posts.claim": {"$exists": false},
            "$or": [
                {"status": {"$ne": "provisioning"}},
                {"op_lease.phase": {"$ne": "executing"}},
            ],
        },
    );
    assert_eq!(
        plan.update(),
        doc! {"$set": {"warm_pool_v2_claim_unsent_settled_at_ms": -1_i64}}
    );
}

#[tokio::test]
async fn the_finality_read_asks_for_its_own_sandbox_and_five_facts() {
    use super::mongo_peer::{batch, Peer};

    let peer = Peer::start([]).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let mut session = peer.client.start_session().await.unwrap();
    let row = doc! {"_id": "sbx", "status": "provisioning"};
    for rows in [vec![row], vec![]] {
        peer.plan([batch("sandboxes", rows.clone())]);
        let observed = store
            .read_pool_finality_parent(&mut session, "sbx")
            .await
            .unwrap();
        assert_eq!(observed, rows.first().cloned());
        let commands = peer.commands();
        let [command] = commands.as_slice() else {
            panic!("expected one read, got {commands:?}");
        };
        assert_eq!(command.get_str("find").unwrap(), "sandboxes");
        assert_eq!(
            command.get_document("filter").unwrap(),
            &doc! {"_id": "sbx"}
        );
        assert_eq!(
            command.get_document("projection").unwrap(),
            &doc! {
                "status": 1,
                "op_lease": 1,
                "op_create_allocation_dispatch": 1,
                "op_create_provider_posts.claim": 1,
                "warm_pool_v2_claim_guard": 1,
            }
        );
        assert_eq!(command.get_document("lsid").unwrap(), session.id());
    }
}
