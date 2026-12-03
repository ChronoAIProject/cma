#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn older_recovery_without_retained_binding_fails_without_reclaiming_original_home() {
    use crate::sandbox::worker::fenced_timeout::PhaseBError;
    use layer2_core::sandbox::store::SandboxWorkerStore;

    let (fixture, active) = active_native().await;
    fixture.backend().lose_process_and_report_suspended().await;
    let recovering = observe_loss(&fixture, &active).await;
    let admitted = fixture.context(&active.id).await;
    let phases = fixture.store.sandbox_phases("reviving");
    let remaining_ms = admitted.lease.lease_until_ms - phases.server_time_ms().await.unwrap();
    if let Ok(remaining_ms) = u64::try_from(remaining_ms) {
        tokio::time::sleep(Duration::from_millis(remaining_ms + 10)).await;
    }
    let Confirmed::Applied(context) = phases
        .claim_expired_operation(&admitted, "fixture-member", admitted.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("the recovery must be claimed by the numbered worker");
    };
    assert_eq!(context.lease.op_id, admitted.lease.op_id);
    assert_eq!(context.lease.op_fence, admitted.lease.op_fence + 1);

    let rows = fixture.database().collection::<Document>("sandboxes");
    let identity = doc! { "_id": active.id.as_str() };
    // Import the historical form without inventing a new operation or changing
    // custody. The loss-issued Revive and its durable history are retained.
    let result = rows
        .update_one(
            doc! {
                "_id": active.id.as_str(),
                "op_lease.op_id": &context.lease.op_id,
                "op_lease.op_fence": i64::try_from(context.lease.op_fence).unwrap(),
            },
            doc! { "$unset": {
                "record.lifecycle.suspended_runtime": "",
                "runtime_image": "",
                "runtime_loss_image": "",
            } },
        )
        .await
        .unwrap();
    assert_eq!(result.modified_count, 1);
    let mut historical = recovering;
    historical.hydrate_operation_lease(Some(context.lease.clone()));
    historical.lifecycle.suspended_runtime = None;
    assert_eq!(fixture.stored(&active.id).await, historical);
    assert!(fixture
        .store
        .runtime_loss_image(&historical)
        .await
        .unwrap()
        .is_none());
    let row = rows.find_one(identity.clone()).await.unwrap().unwrap();
    let calls = fixture.backend().calls.snapshot();
    let original_request = fixture.backend().request().await;
    let worker = fixture.worker(&runtime_image());
    assert_eq!(
        worker.run_one(&active.id, SystemTime::now()).await,
        Err(SandboxStoreError::RetainedRuntimeUnverified),
    );
    let refusal = worker
        .execute_retained_revive(
            &fixture.store,
            &context,
            None,
            &fixture.credential_custody(),
        )
        .await;
    assert!(matches!(
        refusal,
        Err(PhaseBError::RetainedRuntimeUnverified)
    ));
    assert_eq!(rows.find_one(identity).await.unwrap(), Some(row));
    let held = fixture.stored(&active.id).await;
    assert_eq!(held, historical);
    assert_eq!(held.lifecycle.home, active.lifecycle.home);
    assert!(!held.lifecycle.home.unwrap().released);
    assert_eq!(fixture.backend().request().await, original_request);
    assert_eq!(fixture.backend().calls.snapshot(), calls);
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.as_str() == "create")
            .count(),
        1
    );
    fixture.finish().await;
}
