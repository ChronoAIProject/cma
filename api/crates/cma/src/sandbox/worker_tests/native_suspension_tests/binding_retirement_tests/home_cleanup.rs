use super::*;

pub(super) async fn settle_binding_home(
    fixture: &FencedNativeFixture,
    paused: &Sandbox,
    sealed: &Sandbox,
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
) {
    let original = paused
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let binding = paused.retained_runtime_binding().unwrap();
    let request = crate::sandbox::runtime_attachment::retained_runtime_request(
        paused,
        binding,
        IMAGE_DEPLOYMENT,
    )
    .unwrap();
    adapter.verify_suspended_runtime(&request).await.unwrap();
    let native = &fixture.provider.backend;
    let pools = native.pools.as_ref().unwrap();
    assert_eq!(
        HomeVolumeStore::inventory(pools.as_ref()).await.unwrap(),
        vec![original.clone()]
    );
    let backend = &fixture.provider.harness.backend;
    assert!(backend.inventory().await.unwrap().is_empty());

    let outbox = fixture.store.outbox_debts();
    let now = DateTime::now().timestamp_millis();
    let due = outbox
        .due_in(&[sandbox_shard_id(paused.id.as_str())], now, 8)
        .await
        .unwrap();
    let [debt] = due.as_slice() else {
        panic!("expected the original native Home release debt");
    };
    let DebtPayload::Home(target) = &debt.payload else {
        panic!("expected a confirmed native Home");
    };
    assert_eq!(target.home, original.request);
    assert_eq!(target.receipt.as_ref(), Some(&original.receipt));
    assert_eq!(debt.owner_id, paused.owner);
    assert_eq!(
        debt.origin_fence,
        Some(sealed.in_flight_operation().unwrap().op_fence)
    );
    let database = fixture.database();
    // The pool stores this callback. Keep the shared controller state without an Arc back to the pool.
    let mut controller = native.clone();
    controller.pools = None;
    let retained_handle = RuntimeHandle::new(&binding.runtime_id);
    let original_claim = original
        .receipt
        .native_authority
        .as_ref()
        .unwrap()
        .claim
        .clone();
    let store = fixture.store.clone();
    let sandbox_id = paused.id.clone();
    let original_home = paused.lifecycle.home.clone();
    pools.require_home_debt_checkpoint(
        database.collection("outbox_debts"),
        debt.debt_key.clone(),
        backend.clone(),
        Some(Box::new(move |removed_claim: NativePoolClaim| {
            let controller = controller.clone();
            let retained_handle = retained_handle.clone();
            let original_claim = original_claim.clone();
            let store = store.clone();
            let sandbox_id = sandbox_id.clone();
            let original_home = original_home.clone();
            Box::pin(async move {
                assert_eq!(removed_claim, original_claim);
                let parent = store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
                assert_eq!(parent.status, SandboxStatus::Retiring);
                assert_eq!(parent.lifecycle.home, original_home);
                controller
                    .teardown_retained(&retained_handle)
                    .await
                    .unwrap();
                let parent = store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
                assert_eq!(parent.status, SandboxStatus::Retiring);
                assert_eq!(parent.lifecycle.home, original_home);
            })
        })),
    );
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(debt, MEMBER, now, now + 30_000)
        .await
        .unwrap()
    else {
        panic!("expected the original Home debt to be claimable");
    };

    let release = HomeRelease::new(
        adapter.clone(),
        Arc::new(StoredHomeAuthority::new(outbox.clone())),
    );
    let current = || DateTime::now().timestamp_millis() < claim.expires_at_ms;
    let settlement = settle_claimed_home(&release, debt, &claim, &current)
        .await
        .unwrap();
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    let parent = fixture.stored(&paused.id).await;
    assert_eq!(parent.status, SandboxStatus::Retiring);
    assert_eq!(parent.lifecycle.home, paused.lifecycle.home);
    assert_eq!(
        outbox
            .finish_claim(&claim, settlement, DateTime::now().timestamp_millis())
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    let parent = fixture.stored(&paused.id).await;
    assert_eq!(parent.status, SandboxStatus::Retiring);
    assert_eq!(parent.lifecycle.home, paused.lifecycle.home);
    assert!(pools.inventory_claims().await.unwrap().is_empty());
    assert!(HomeVolumeStore::inventory(pools.as_ref())
        .await
        .unwrap()
        .is_empty());
}
