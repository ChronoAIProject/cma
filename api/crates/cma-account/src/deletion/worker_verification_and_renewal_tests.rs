use super::*;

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
