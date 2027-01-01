#[tokio::test]
async fn contradictory_verification_evidence_leaves_the_receipt_and_prior_progress_intact() {
    let mut nonzero = clean_residue();
    nonzero.records.insert("agents".into(), 1);
    for (residue, checkpoint) in [
        (clean_residue(), None),
        (clean_residue(), Some(ErasureCheckpoint("malformed".into()))),
        (
            nonzero,
            Some(ErasureCheckpoint("unexpected-evidence".into())),
        ),
    ] {
        let store = Arc::new(MemoryAccountDeletionStore::default());
        let deletion = requested(&store).await;
        let mut script = every_step(&deletion.id);
        *script.last_mut().unwrap() = Ok(StepOutcome::Verified {
            residue,
            checkpoint,
        });
        let effects = Scripted::new(script);
        let worker = worker(store.clone(), effects.clone());
        for _ in 1..ERASURE_ORDER.len() {
            worker.tick().await.unwrap();
        }
        let before = store.get(&deletion.id).await.unwrap().unwrap();
        assert_eq!(worker.tick().await, Err(AccountDeletionError::Invalid));
        let after = store.get(&deletion.id).await.unwrap().unwrap();
        assert_eq!(after.status, AccountDeletionStatus::Running);
        assert_eq!(after.step, ErasureStep::VerifyNoResidue);
        assert_eq!(after.residue, before.residue);
        assert_eq!(after.inventory, before.inventory);
        assert_eq!(after.steps, before.steps);
        assert_eq!(after.event_seq, before.event_seq + 1);
        assert!(after.completed_at.is_none());
        assert!(effects.completed.lock().unwrap().is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn model_renewal_distinguishes_stale_fence_from_invalid_revision() {
    let store = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = requested(&store).await;
    let claimed = store
        .claim_due("replica-a", &crate::now_rfc3339(), LEASE)
        .await
        .unwrap()
        .unwrap();
    let lease = claimed.work.lease.clone().unwrap();
    let worker = worker(store.clone(), Arc::new(Stalled));

    let mut expired = claimed.clone();
    expired.work.lease.as_mut().unwrap().expires_at = crate::now_rfc3339();
    assert!(worker
        .renewing(&mut expired, &lease, std::future::pending())
        .await
        .unwrap()
        .is_none());

    let mut overflow = claimed.clone();
    overflow.revision = u64::MAX;
    assert_eq!(
        worker
            .renewing(&mut overflow, &lease, std::future::pending())
            .await
            .unwrap_err(),
        AccountDeletionError::Invalid
    );
    assert_eq!(store.get(&deletion.id).await.unwrap(), Some(claimed));
}

#[tokio::test]
async fn an_expired_claim_never_polls_the_effect() {
    let store = Arc::new(MemoryAccountDeletionStore::default());
    let receipt = store
        .request(&SubjectId::new("owner"), "erase", HELD_CLAIM_AT)
        .await
        .unwrap();
    let effects = Scripted::new(Vec::new());
    let expired_worker = worker(
        Arc::new(Faulty(store.clone(), Fault::ExpiredClaim)),
        effects.clone(),
    );

    assert_eq!(
        expired_worker.tick().await.unwrap(),
        ErasureTick::Lost(receipt.id.clone())
    );
    assert!(effects.ran.lock().unwrap().is_empty());
    let claimed = store.get(&receipt.id).await.unwrap().unwrap();
    assert_eq!(claimed.step, ErasureStep::Inventory);
    assert_eq!(claimed.event_seq, receipt.event_seq + 1);
    assert_eq!(
        claimed.work.lease.unwrap().expires_at,
        "2026-01-01T00:00:30Z"
    );

    let fresh_effects = Scripted::new(vec![inventoried("sandboxes", &receipt.inventory)]);
    let fresh_worker = AccountErasureWorker::new(
        store.clone(),
        fresh_effects.clone(),
        "replica-b",
        LEASE,
        RETENTION,
    );
    assert_eq!(
        fresh_worker.tick().await.unwrap(),
        ErasureTick::Committed(receipt.id.clone())
    );
    assert_eq!(*fresh_effects.ran.lock().unwrap(), [ErasureStep::Inventory]);
    let advanced = store.get(&receipt.id).await.unwrap().unwrap();
    assert_eq!(advanced.step, ErasureStep::RetireSandboxes);
}
