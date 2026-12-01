use super::*;
use cma_am_mongo_primitives::guarded::TransitionOutcome;

async fn admitted(store: &MongoSandboxStore) -> OperationContext {
    let parent = crate::store::sandbox_mongo_integration_tests::workspace_admission_tests::admit_provisioning_sandbox(
        store,
        provisioning_sandbox(Kind::Sandbox.id()),
    )
    .await;
    let admitted = Kind::Sandbox
        .sandbox_operation(store)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admitted.lease.op_fence, 1);
    assert_eq!(parent.operation_lease(), Some(&admitted.lease));
    Kind::Sandbox.expire(store).await;
    assert_eq!(
        Kind::Sandbox
            .claim(store, "original", at(0), at(5))
            .await
            .unwrap(),
        Some(2)
    );
    let claimed = Kind::Sandbox
        .sandbox_operation(store)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.begin_cold_create_allocation(&claimed).await.unwrap(),
        TransitionOutcome::Applied
    );
    claimed
}

async fn renew(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) -> Result<Confirmed<ActiveOpLease>, SandboxStoreError> {
    let phases = store.sandbox_phases("provisioning");
    phases
        .renew_operation_lease(ctx, phases.server_time_ms().await?)
        .await
}

async fn publish(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    before: &Sandbox,
) -> Result<TransitionOutcome, SandboxStoreError> {
    let mut next = before.clone();
    next.name = "authorized-publication".into();
    next.revision += 1;
    store
        .save_cold_create_progress(ctx, before.revision, &next)
        .await
}

async fn snapshot(store: &MongoSandboxStore, ctx: &OperationContext) -> Sandbox {
    store.get_sandbox(&ctx.sandbox_id).await.unwrap().unwrap()
}

pub(super) async fn malformed_claim() {
    let (client, name) = database("numbered_scalar_identity").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let independent = peer(&name).await;
    let ctx = admitted(&store).await;
    let snapshot = snapshot(&store, &ctx).await;
    let original = Kind::Sandbox.row(&independent).await;
    for fields in [
        doc! {"op_lease.owner_member": ["original"]},
        doc! {"op_lease.op_fence": [2_i64]},
        doc! {"op_lease.op_fence": 2.0_f64},
        doc! {"op_lease.op_id": [Bson::Null]},
    ] {
        Kind::Sandbox.set(&independent, fields).await;
        let malformed = Kind::Sandbox.row(&independent).await;
        assert!(!matches!(
            renew(&store, &ctx).await,
            Ok(Confirmed::Applied(_) | Confirmed::Replayed(_))
        ));
        assert!(!matches!(
            publish(&store, &ctx, &snapshot).await,
            Ok(TransitionOutcome::Applied)
        ));
        assert_eq!(Kind::Sandbox.row(&independent).await, malformed);
        Kind::Sandbox
            .rows(&independent)
            .replace_one(doc! {"_id":Kind::Sandbox.id()}, original.clone())
            .await
            .unwrap();
    }
    assert_eq!(
        publish(&store, &ctx, &snapshot).await.unwrap(),
        TransitionOutcome::Applied
    );
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn publication_expiry() {
    let (client, name) = database("numbered_publication_expiry").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let independent = peer(&name).await;
    let ctx = admitted(&store).await;
    let old = snapshot(&store, &ctx).await;
    tokio::time::sleep(Duration::from_millis(25)).await;
    let renewed = match renew(&independent, &ctx).await.unwrap() {
        Confirmed::Applied(lease) | Confirmed::Replayed(lease) => lease,
        other => panic!("expected live incumbent renewal, got {other:?}"),
    };
    assert!(renewed.lease_until_ms > ctx.lease.lease_until_ms);
    assert_eq!(renewed.op_fence, ctx.lease.op_fence);
    assert_eq!(
        publish(&store, &ctx, &old).await.unwrap(),
        TransitionOutcome::Applied
    );
    let after = Kind::Sandbox
        .sandbox_operation(&independent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.lease, renewed);
    let current = snapshot(&store, &after).await;
    assert_eq!(current.name, "authorized-publication");
    assert_eq!(current.revision, old.revision + 1);
    Kind::Sandbox.expire(&independent).await;
    let before = Kind::Sandbox.row(&independent).await;
    assert_eq!(
        publish(&store, &after, &current).await.unwrap(),
        TransitionOutcome::Superseded
    );
    assert_eq!(Kind::Sandbox.row(&independent).await, before);
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn takeover() {
    let (client, name) = database("numbered_publication_takeover").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let independent = peer(&name).await;
    let predecessor = admitted(&store).await;
    Kind::Sandbox.expire(&independent).await;
    assert_eq!(
        Kind::Sandbox
            .claim(&independent, "successor", at(0), at(15))
            .await
            .unwrap(),
        Some(3)
    );
    let successor = Kind::Sandbox
        .sandbox_operation(&independent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(successor.lease.op_id, predecessor.lease.op_id);
    assert_eq!(
        successor.lease.originating_fence(),
        predecessor.lease.originating_fence()
    );
    assert_eq!(successor.owner_epoch, predecessor.owner_epoch + 1);
    let snapshot = snapshot(&independent, &successor).await;
    let before = Kind::Sandbox.row(&independent).await;
    assert_eq!(
        renew(&store, &predecessor).await.unwrap(),
        Confirmed::StaleFence
    );
    assert_eq!(
        publish(&store, &predecessor, &snapshot).await.unwrap(),
        TransitionOutcome::StaleFence
    );
    assert_eq!(Kind::Sandbox.row(&independent).await, before);
    assert_eq!(
        publish(&independent, &successor, &snapshot).await.unwrap(),
        TransitionOutcome::Applied
    );
    let after = independent
        .get_sandbox(&successor.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.revision, snapshot.revision + 1);
    assert_eq!(after.name, "authorized-publication");
    assert_eq!(after.operation_lease(), Some(&successor.lease));
    client.database(&name).drop().await.unwrap();
}
