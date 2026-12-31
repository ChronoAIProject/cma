use super::*;
use crate::agent_manager::takeover::{CustodyRequest, MongoOperationGrant, ReceiverGrantStore};
use crate::sandbox::native_prepared::worker_v2::tests::test_routing;
use cma_core_store::sandbox_transactions::receiver_incarnation::ReceiverIncarnationTarget;
use layer3_adapter::owner_protocol::{SandboxOwnerRecord, SandboxOwnerWatermark};
use layer3_adapter::wire::v4::RuntimeIdentity;
use mongodb::bson::Document;
use std::sync::Arc;
use tokio::time::Instant;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn retained_dispatch_grant_reads_once_and_rechecks_after_acknowledgement() {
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
