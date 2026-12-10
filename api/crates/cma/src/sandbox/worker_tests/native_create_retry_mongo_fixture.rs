use super::*;

pub(super) async fn due_successor(
    fixture: &ColdFixture,
    previous: &OperationContext,
    attempt: u32,
    refuse_early: bool,
) -> OperationContext {
    let store = &fixture.mongo.store;
    let phases = store.sandbox_phases("provisioning");
    let current = fixture.read_scheduled_context().await;
    assert_eq!(current.lease.op_id, previous.lease.op_id);
    assert_eq!(
        current.lease.originating_fence(),
        previous.lease.originating_fence()
    );
    assert_eq!(current.lease.op_fence, previous.lease.op_fence);
    assert_eq!(current.attempt, attempt);
    let ready_at = retry_due_at(fixture, &current).await;
    let member = format!("replacement-{attempt}");
    let epoch = current.owner_epoch + 1;
    if refuse_early {
        assert_eq!(
            phases
                .claim_expired_operation(&current, &member, epoch)
                .await
                .unwrap(),
            Confirmed::Superseded
        );
    }
    let wait = current.lease.lease_until_ms.max(ready_at) - phases.server_time_ms().await.unwrap();
    if wait >= 0 {
        let delay = Duration::from_millis(u64::try_from(wait + 1).unwrap());
        tokio::task::spawn_blocking(move || std::thread::sleep(delay))
            .await
            .unwrap();
    }
    let Confirmed::Applied(successor) = phases
        .claim_expired_operation(&current, &member, epoch)
        .await
        .unwrap()
    else {
        panic!("the original numbered Create must become due");
    };
    assert_eq!(successor.lease.op_fence, current.lease.op_fence + 1);
    assert_eq!(successor.lease.op_id, current.lease.op_id);
    assert_eq!(successor.attempt, attempt);
    successor
}

pub(super) async fn retry_due_at(fixture: &ColdFixture, ctx: &OperationContext) -> i64 {
    fixture
        .mongo
        .rows
        .find_one(doc! {"_id": ctx.resource_id()})
        .await
        .unwrap()
        .unwrap()
        .get_i64("op_retry_at_ms")
        .unwrap()
}

pub(super) async fn reopen_cold_store(fixture: &mut ColdFixture) {
    fixture.mongo.store = crate::store::MongoSandboxStore::open(
        &fixture.mongo.client,
        &fixture.mongo.rows.namespace().db,
    )
    .await
    .unwrap();
}
