use super::*;
use layer2_core::sandbox::store::{WORK_LEASE_SECONDS, WORK_RENEW_SECONDS};

#[tokio::test]
async fn stale_mint_worker_is_fenced_after_lease_takeover() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    harness.run(&created.id, now).await;
    harness.run(&created.id, now).await;
    assert_eq!(
        harness.stored(&created.id).await.work.step,
        SandboxWorkStep::MintInitialCredential
    );

    let blocking = BlockingCredentials::new(Arc::clone(&harness.credentials));
    let credentials: Arc<dyn SandboxCredentialController> = blocking.clone();
    let worker_a = harness.worker_with(
        "stale-worker",
        Arc::clone(&credentials),
        Duration::from_secs(1),
    );
    let worker_b = harness.worker_with("takeover-worker", credentials, Duration::from_secs(1));
    let entered = blocking.entered.notified();
    let id = created.id.clone();
    let stale = tokio::spawn(async move { worker_a.run_one(&id, now).await });
    entered.await;

    assert!(worker_b
        .run_one(
            &created.id,
            now + Duration::from_secs(WORK_LEASE_SECONDS + 1)
        )
        .await
        .unwrap());
    assert_eq!(
        harness.stored(&created.id).await.work.step,
        SandboxWorkStep::DeliverInitialCredential
    );
    blocking.release.notify_one();

    assert_eq!(stale.await.unwrap(), Err(SandboxStoreError::Conflict));
    assert_eq!(
        harness.stored(&created.id).await.work.step,
        SandboxWorkStep::DeliverInitialCredential
    );
}

#[tokio::test(start_paused = true)]
async fn single_manager_sweep_claims_next_sandbox_with_fresh_time() {
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let mut sandboxes = [harness.create().await, harness.create().await];
    sandboxes.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    let [first, second] = sandboxes;
    let now = start_time(&first).max(start_time(&second));
    harness.run(&first.id, now).await;
    harness.run(&first.id, now).await;

    let blocked = BlockingCredentials::new(harness.credentials.clone());
    let worker = harness.worker_with("single-manager", blocked.clone(), Duration::from_secs(60));
    let sweep = tokio::spawn(async move { worker.run_due(now).await });
    blocked.entered.notified().await;
    let interval = Duration::from_secs(WORK_RENEW_SECONDS);
    for _ in 0..6 {
        tokio::time::advance(interval).await;
        tokio::task::yield_now().await;
    }
    blocked.release.notify_one();

    assert_eq!(sweep.await.unwrap(), Ok(2));
    let row = harness.stored(&second.id).await;
    assert_eq!(row.status, SandboxStatus::Active);
    assert!(row.updated_at >= rfc3339_at(now + 6 * interval));
}
