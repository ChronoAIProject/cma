use super::*;
const NOW: &str = "2026-11-14T00:00:00Z";
#[tokio::test]
async fn latest_prefers_active_when_requests_share_the_same_second() {
    let owner = SubjectId::new("owner");
    let mut completed = AccountDeletion::request(
        AccountDeletionId(format!("acd_{}", "f".repeat(32))),
        owner.clone(),
        NOW,
    )
    .unwrap();
    completed.step = ErasureStep::VerifyNoResidue;
    completed.residue = Some(ResidueReport {
        keys: KeyReceipt {
            remaining: 0,
            empty_at: Some(NOW.into()),
        },
        ..ResidueReport::default()
    });
    let fence = completed
        .claim("worker", NOW, Duration::from_secs(90))
        .unwrap();
    completed
        .complete(fence, NOW, Duration::from_secs(37 * 86400))
        .unwrap();
    let active = AccountDeletion::request(
        AccountDeletionId(format!("acd_{}", "0".repeat(32))),
        owner.clone(),
        NOW,
    )
    .unwrap();
    let records = BTreeMap::from([
        (completed.id.clone(), completed),
        (active.id.clone(), active.clone()),
    ]);
    let store = MemoryAccountDeletionStore(Mutex::new(State {
        records,
        ..State::default()
    }));
    let completed = store.0.lock().unwrap().records
        [&AccountDeletionId(format!("acd_{}", "f".repeat(32)))]
        .clone();
    assert_eq!(
        store.committed(&completed, None).await,
        Err(AccountDeletionError::Invalid)
    );
    assert_eq!(store.latest(&owner).await.unwrap().unwrap().id, active.id);
    assert!(store
        .latest(&SubjectId::new("other"))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn active_request_key_storage_is_bounded_and_owner_scoped() {
    let store = MemoryAccountDeletionStore::default();
    let owner = SubjectId::new("owner");
    let first = store.request(&owner, "original", NOW).await.unwrap();
    for index in 0..128 {
        let key = format!("later-{index}");
        assert_eq!(store.request(&owner, &key, NOW).await.unwrap().id, first.id);
        assert!(store.replay(&owner, &key).await.unwrap().is_none());
    }
    assert_eq!(store.0.lock().unwrap().keys.len(), 1);
    assert_eq!(
        store.replay(&owner, "original").await.unwrap().unwrap().id,
        first.id
    );
    assert!(store
        .replay(&SubjectId::new("other"), "original")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn revision_only_commits_preserve_contiguous_event_sequences() {
    let store = MemoryAccountDeletionStore::default();
    store.0.lock().unwrap().commit_now = Some(NOW.into());
    let owner = SubjectId::new("owner");
    let requested = store.request(&owner, "original", NOW).await.unwrap();
    let mut record = store
        .claim_due("worker", NOW, Duration::from_secs(90))
        .await
        .unwrap()
        .unwrap();
    let lease = record.work.lease.clone().unwrap();
    let revision = record.revision;
    record
        .renew(lease.fence, "2026-11-14T00:01:00Z", Duration::from_secs(90))
        .unwrap();
    store.0.lock().unwrap().commit_now = Some("2026-11-14T00:01:00Z".into());
    store
        .commit(record.clone(), vec![], revision, Some(&lease.token), None)
        .await
        .unwrap();
    let revision = record.revision;
    record
        .defer(lease.fence, "2026-11-14T00:01:00Z", "2026-11-14T00:03:00Z")
        .unwrap();
    store
        .commit(record, vec![], revision, Some(&lease.token), None)
        .await
        .unwrap();
    assert!(store
        .claim_due("other", "2026-11-14T00:02:00Z", Duration::from_secs(90))
        .await
        .unwrap()
        .is_none());
    let mut record = store
        .claim_due("other", "2026-11-14T00:03:00Z", Duration::from_secs(90))
        .await
        .unwrap()
        .unwrap();
    let lease = record.work.lease.clone().unwrap();
    let revision = record.revision;
    let event = record
        .advance(lease.fence, "2026-11-14T00:03:00Z", BTreeMap::new())
        .unwrap();
    store.0.lock().unwrap().commit_now = Some("2026-11-14T00:03:00Z".into());
    store
        .commit(record, vec![event], revision, Some(&lease.token), None)
        .await
        .unwrap();
    assert_eq!(
        store.0.lock().unwrap().events[&requested.id]
            .iter()
            .map(|event| event.seq)
            .collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
}

#[tokio::test]
async fn caller_lease_token_is_required_even_with_current_revision() {
    let store = MemoryAccountDeletionStore::default();
    store.0.lock().unwrap().commit_now = Some(NOW.into());
    let owner = SubjectId::new("owner");
    store.request(&owner, "original", NOW).await.unwrap();
    let mut record = store
        .claim_due("worker", NOW, Duration::from_secs(90))
        .await
        .unwrap()
        .unwrap();
    let lease = record.work.lease.clone().unwrap();
    let revision = record.revision;
    record
        .renew(lease.fence, NOW, Duration::from_secs(90))
        .unwrap();
    assert_eq!(
        store
            .commit(
                record.clone(),
                vec![],
                revision,
                Some("wrong-lease-token"),
                None
            )
            .await,
        Err(AccountDeletionError::StaleFence)
    );
    store
        .commit(record, vec![], revision, Some(&lease.token), None)
        .await
        .unwrap();
}

#[tokio::test]
async fn checkpoint_and_receipt_commit_together_under_the_lease() {
    let store = MemoryAccountDeletionStore::default();
    store.0.lock().unwrap().commit_now = Some(NOW.into());
    let owner = SubjectId::new("owner");
    let requested = store.request(&owner, "original", NOW).await.unwrap();
    let claimed = store
        .claim_due("worker", NOW, Duration::from_secs(90))
        .await
        .unwrap()
        .unwrap();
    let lease = claimed.work.lease.as_ref().unwrap();
    let revision = claimed.revision;
    let mut advanced = claimed.clone();
    let event = advanced.advance(lease.fence, NOW, BTreeMap::new()).unwrap();
    let checkpoint = ErasureCheckpoint("progress".into());
    assert!(store.committed(&claimed, None).await.unwrap());
    assert!(!store.committed(&claimed, Some(&checkpoint)).await.unwrap());

    // The original holder still owns the same revision and token at expiry.
    store.0.lock().unwrap().commit_now = Some(lease.expires_at.clone());
    assert_eq!(
        store
            .commit(
                advanced.clone(),
                vec![event.clone()],
                revision,
                Some(&lease.token),
                Some(checkpoint.clone()),
            )
            .await,
        Err(AccountDeletionError::StaleFence)
    );
    {
        let state = store.0.lock().unwrap();
        assert_eq!(state.records[&requested.id], claimed);
        assert_eq!(state.events[&requested.id].len(), 2);
        assert!(!state.checkpoints.contains_key(&requested.id));
    }
    store.0.lock().unwrap().commit_now = Some(NOW.into());

    assert_eq!(
        store
            .commit(
                advanced.clone(),
                vec![event.clone()],
                revision,
                Some("stale-token"),
                Some(checkpoint.clone()),
            )
            .await,
        Err(AccountDeletionError::StaleFence)
    );
    {
        let state = store.0.lock().unwrap();
        assert_eq!(state.records[&requested.id], claimed);
        assert_eq!(state.events[&requested.id].len(), 2);
        assert!(!state.checkpoints.contains_key(&requested.id));
    }

    store
        .commit(
            advanced.clone(),
            vec![event.clone()],
            revision,
            Some(&lease.token),
            Some(checkpoint.clone()),
        )
        .await
        .unwrap();
    assert!(store.committed(&advanced, Some(&checkpoint)).await.unwrap());
    assert!(!store
        .committed(&advanced, Some(&ErasureCheckpoint("other".into())))
        .await
        .unwrap());
    let state = store.0.lock().unwrap();
    assert_eq!(state.records[&requested.id], advanced);
    assert_eq!(state.events[&requested.id].last(), Some(&event));
    assert_eq!(
        state.checkpoints[&requested.id],
        (advanced.revision, checkpoint)
    );
}

#[tokio::test]
async fn malformed_memory_lease_expiry_refuses_persistence_and_checkpoint_authority() {
    let store = MemoryAccountDeletionStore::default();
    let owner = SubjectId::new("owner");
    store.request(&owner, "original", NOW).await.unwrap();
    let duration = Duration::from_secs(90);
    let claimed = store
        .claim_due("worker", NOW, duration)
        .await
        .unwrap()
        .unwrap();
    let id = &claimed.id;
    let lease = claimed.work.lease.as_ref().unwrap();
    let prior = (
        claimed.revision - 1,
        ErasureCheckpoint("prior-progress".into()),
    );
    let original_events = {
        let mut state = store.0.lock().unwrap();
        state.commit_now = Some(NOW.into());
        state.checkpoints.insert(id.clone(), prior.clone());
        state.events[id].clone()
    };

    let malformed = "9999-02-30T00:00:00Z";
    assert!(malformed > NOW);
    let mut renewal = claimed.clone();
    renewal.renew(lease.fence, NOW, duration).unwrap();
    renewal.work.lease.as_mut().unwrap().expires_at = malformed.into();
    assert_eq!(
        store
            .commit(renewal, vec![], claimed.revision, Some(&lease.token), None)
            .await,
        Err(AccountDeletionError::Invalid)
    );
    {
        let state = store.0.lock().unwrap();
        assert_eq!(&state.records[id], &claimed);
        assert_eq!(&state.events[id], &original_events);
        assert_eq!(&state.checkpoints[id], &prior);
    }

    let mut advanced = claimed.clone();
    let event = advanced.advance(lease.fence, NOW, BTreeMap::new()).unwrap();
    let mut corrupted = claimed.clone();
    corrupted.work.lease.as_mut().unwrap().expires_at = malformed.into();
    store
        .0
        .lock()
        .unwrap()
        .records
        .insert(id.clone(), corrupted.clone());
    assert_eq!(
        store
            .commit(
                advanced,
                vec![event],
                claimed.revision,
                Some(&lease.token),
                Some(ErasureCheckpoint("new-progress".into())),
            )
            .await,
        Err(AccountDeletionError::Invalid)
    );
    let state = store.0.lock().unwrap();
    assert_eq!(&state.records[id], &corrupted);
    assert_eq!(&state.events[id], &original_events);
    assert_eq!(&state.checkpoints[id], &prior);
}
