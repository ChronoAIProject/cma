use super::*;
use crate::agent_manager::takeover::{
    receiver_gate_port::ReceiverGatePort, CustodyRequest, DurableSandboxReceiverCustody,
    MongoOperationGrant, ReceiverGrantStore, SandboxOperationAuthority,
};
use crate::sandbox::native_prepared::worker_v2::tests::test_routing;
use crate::sandbox::worker::SandboxReceiverCustody;
use cma_core_store::sandbox_transactions::receiver_incarnation::ReceiverIncarnationTarget;
use layer3_adapter::owner_protocol::{
    SandboxOwnerRecord, SandboxOwnerWatermark, SandboxReceiverLease,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::RuntimeHandle;
use mongodb::bson::{self, DateTime, Document};
use std::sync::Arc;
use tokio::time::Instant;

async fn bound_dispatch_fixture() -> (
    mongodb::Client,
    String,
    MongoSandboxStore,
    Sandbox,
    OperationContext,
    ReviveBatchDispatch,
    RuntimeIdentity,
) {
    let (client, name, store, sandbox, ctx, dispatch, _) = prepared_dispatch_fixture().await;
    let target = ReceiverIncarnationTarget {
        revision: sandbox.revision,
        runtime_id: &dispatch.runtime_id,
        generation: ctx.runtime_generation,
        home_identity: &dispatch.home_identity,
    };
    let receiver = RuntimeIdentity {
        sandbox_id: sandbox.id.to_string(),
        generation: ctx.runtime_generation,
        boot_id: dispatch.boot_id.clone(),
        home_identity: dispatch.home_identity.clone(),
    };
    let reservation = store
        .reserve_receiver_incarnation(&ctx, target)
        .await
        .unwrap();
    let watermark = SandboxOwnerWatermark {
        receiver: receiver.clone(),
        record: SandboxOwnerRecord::Absent,
    };
    store
        .bind_receiver_incarnation(
            &ctx,
            &reservation,
            &dispatch.runtime_id,
            &receiver,
            Some(&watermark),
        )
        .await
        .unwrap();
    let ctx = store
        .read_admitted_sandbox_operation(
            &sandbox.id,
            layer2_core::sandbox_shard_id(sandbox.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    (client, name, store, sandbox, ctx, dispatch, receiver)
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn retained_dispatch_grant_reads_once_and_rechecks_after_acknowledgement() {
    let (client, name, store, sandbox, ctx, _, receiver) = bound_dispatch_fixture().await;
    let (_, routing, _) = test_routing(&ctx.lease.owner_member);
    let view = routing.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let grants = MongoOperationGrant {
        store: Arc::new(store),
        routing,
    };
    let request = CustodyRequest::Operation(&ctx);
    let db = client.database(&name);
    db.run_command(doc! {"profile": 2, "slowms": 0})
        .await
        .unwrap();
    let grant = grants
        .committed_grant(&scope, request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(grant.target.runtime, receiver);
    for _ in 0..2 {
        assert!(grants
            .confirm_grant(&scope, request, &grant)
            .await
            .unwrap()
            .is_some());
    }
    db.run_command(doc! {"profile": 0}).await.unwrap();
    let observations = db
        .collection::<Document>("system.profile")
        .count_documents(doc! {
            "$or":[{"command.find":"sandboxes"},{"command.aggregate":"sandboxes"}]
        })
        .await
        .unwrap();
    assert_eq!(
        observations, 3,
        "each grant boundary needs one new Sandbox observation"
    );

    // The owner epoch stays the same. A post-ACK observation must still see
    // withdrawal of the installed receiver and refuse the previously valid grant.
    grants
        .store
        .sandboxes
        .update_one(
            doc! {"_id":sandbox.id.as_str()},
            doc! {"$unset":{"sandbox_receiver_owner":""}},
        )
        .await
        .unwrap();
    assert!(grants
        .confirm_grant(&scope, request, &grant)
        .await
        .unwrap()
        .is_none());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn startup_revive_refreshes_the_committed_grant_and_preserves_its_hard_stop() {
    for (grant_ms, hard_budget_ms, expected) in [
        (5_000, 12_000, SandboxReceiverLease::Startup),
        (2_500, 2_600, SandboxReceiverLease::Standard),
    ] {
        let (client, name, store, sandbox, mut ctx, dispatch, receiver) =
            bound_dispatch_fixture().await;
        let (_, routing, _) = test_routing(&ctx.lease.owner_member);
        let view = routing.snapshot(Instant::now()).unwrap();
        let scope = view.work_scope().unwrap();
        let now = DateTime::now().timestamp_millis();
        ctx.lease.lease_until_ms = now + grant_ms;
        ctx.lease.deadline_at_ms = now + hard_budget_ms;
        let id = sandbox.id.as_str();
        let saved = store
            .sandboxes
            .update_one(
                doc! { "_id": id },
                doc! { "$set": { "op_lease": bson::serialize_to_document(&ctx.lease).unwrap() } },
            )
            .await
            .unwrap();
        assert_eq!(saved.matched_count, 1);

        let handle = RuntimeHandle::new(&dispatch.runtime_id);
        let port = ReceiverGatePort::new(handle).with_startup_offers(true);
        let store = Arc::new(store);
        let custody = DurableSandboxReceiverCustody::new(
            Arc::new(MongoOperationGrant {
                store: store.clone(),
                routing,
            }),
            Arc::new(port),
        );

        let Some(SandboxOperationAuthority::Receiver(confirmed)) =
            custody.confirm_operation(&scope, &ctx).await.unwrap()
        else {
            panic!("the live grant should cover the expected receiver offer");
        };
        assert_eq!(confirmed.lease, expected);
        assert_eq!(confirmed.acknowledgement.owner.runtime, receiver);

        let shard = layer2_core::sandbox_shard_id(id);
        let admitted = store
            .read_admitted_sandbox_operation(&sandbox.id, shard)
            .await
            .unwrap()
            .unwrap();
        assert!(admitted.lease.renews(&ctx.lease));
        assert_eq!(admitted.lease.deadline_at_ms, ctx.lease.deadline_at_ms);
        assert_eq!(admitted.lease.lease_until_ms, ctx.lease.lease_until_ms);

        client.database(&name).drop().await.unwrap();
    }
}
