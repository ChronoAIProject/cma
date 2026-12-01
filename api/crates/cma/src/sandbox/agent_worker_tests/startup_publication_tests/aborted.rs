use super::*;

#[tokio::test]
async fn unchanged_agent_after_aborted_publication_reuses_its_open_identity() {
    use crate::sandbox::agent_worker_tests::startup_scheduling_tests::{
        claim_memory_startup, memory_startup_receipt,
    };
    use layer2_core::sandbox::store::AgentStartupPublication;

    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let current = harness.admit("aborted-publication-reuse", Vec::new()).await;
    let claim = claim_memory_startup(&harness, &current).await;
    let proof = memory_startup_receipt(&harness, &claim).await;
    let pending = harness.stored(&current.id).await;
    assert_eq!(pending.status, AgentStatus::Starting);
    assert_eq!(pending.operation_lease(), Some(&claim.lease));
    assert!(pending.conversation.conversation_id.is_none());
    let repeated = memory_startup_receipt(&harness, &claim).await;
    assert_eq!(proof, repeated);
    assert_eq!(
        harness
            .store
            .publish_startup_ready(&claim, &proof, &rfc3339_at(SystemTime::now()),)
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    let ready = harness.stored(&current.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(proof.conversation_id.as_str())
    );
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(snapshot.worktrees.len(), 1);
    assert_eq!(snapshot.homes.len(), 1);
    assert_eq!(snapshot.agents.len(), 1);
}

#[tokio::test]
async fn unchanged_agent_conflicts_remain_bounded_without_releasing_claim() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let (current, parent) = claimed_startup(&harness).await;
    let calls = AtomicUsize::new(0);
    let result = harness
        .worker
        .retry_startup_publication(current.clone(), &parent, harness.now, |_, _| {
            calls.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Err::<(), _>(SandboxStoreError::Conflict))
        })
        .await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(calls.load(Ordering::SeqCst), 8);
    assert_eq!(harness.stored(&current.id).await, current);
}

#[tokio::test]
async fn unchanged_agent_conflict_still_checks_parent_retirement() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let (current, parent) = claimed_startup(&harness).await;
    let calls = AtomicUsize::new(0);
    let result = harness
        .worker
        .retry_startup_publication(current.clone(), &parent, harness.now, |_, at| {
            calls.fetch_add(1, Ordering::SeqCst);
            let store = harness.store.clone();
            let mut retired = parent.clone();
            async move {
                let expected = retired.revision;
                let admitted_ms = i64::try_from(
                    at.duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap()
                        .as_millis(),
                )
                .unwrap();
                let lease = ActiveOpLease::successor(
                    retired.operation_lease(),
                    format!("retire:{}", retired.id),
                    MajorOpKind::RetireSandbox,
                    "retirement-fixture".into(),
                    admitted_ms,
                )
                .unwrap();
                retired.begin_retirement(rfc3339_at(at), lease).unwrap();
                store.save_sandbox(expected, retired).await.unwrap();
                Err::<(), _>(SandboxStoreError::Conflict)
            }
        })
        .await;
    assert_eq!(result, Err(SandboxStoreError::Conflict));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(harness.stored(&current.id).await, current);
}

#[tokio::test(start_paused = true)]
async fn startup_publication_checks_expiry_before_first_attempt_and_after_conflict() {
    for expires_during_conflict in [false, true] {
        let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        let (current, parent) = claimed_startup(&harness).await;
        let calls = AtomicUsize::new(0);
        let now = if expires_during_conflict {
            harness.now
        } else {
            harness.now + Duration::from_secs(30)
        };
        let result = harness
            .worker
            .retry_startup_publication(current.clone(), &parent, now, |mut candidate, _| {
                calls.fetch_add(1, Ordering::SeqCst);
                let store = harness.store.clone();
                async move {
                    let revision = candidate.revision;
                    candidate.revision += 1;
                    candidate.title = Some("Owner title".into());
                    store.save_agent(revision, candidate).await.unwrap();
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    Err::<(), _>(SandboxStoreError::Conflict)
                }
            })
            .await;
        assert!(matches!(result, Err(SandboxStoreError::Conflict)));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            usize::from(expires_during_conflict)
        );
        let after = harness.stored(&current.id).await;
        assert_eq!(after.work, current.work);
        assert!(after.work.receipts.is_empty());
    }
}

#[tokio::test]
async fn startup_publication_bounds_metadata_retries_without_releasing_lease() {
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let (current, parent) = claimed_startup(&harness).await;
    let calls = AtomicUsize::new(0);
    let result = harness
        .worker
        .retry_startup_publication(current.clone(), &parent, harness.now, |mut candidate, _| {
            let attempt = calls.fetch_add(1, Ordering::SeqCst);
            let store = harness.store.clone();
            async move {
                let revision = candidate.revision;
                candidate.revision += 1;
                candidate.title = Some(format!("Owner title {attempt}"));
                store.save_agent(revision, candidate).await.unwrap();
                Err::<(), _>(SandboxStoreError::Conflict)
            }
        })
        .await;
    assert!(matches!(result, Err(SandboxStoreError::Conflict)));
    assert_eq!(calls.load(Ordering::SeqCst), 8);
    assert_eq!(harness.stored(&current.id).await.work, current.work);
}

#[tokio::test]
async fn startup_publication_does_not_retry_ambiguous_or_nonrevision_failures() {
    for error in [
        SandboxStoreError::Unavailable("unknown commit".into()),
        SandboxStoreError::SequenceConflict,
        SandboxStoreError::NotFound,
        SandboxStoreError::Corrupt("invalid log".into()),
    ] {
        let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
        let (current, parent) = claimed_startup(&harness).await;
        let expected = error.to_string();
        let mut error = Some(error);
        let result = harness
            .worker
            .retry_startup_publication(current.clone(), &parent, harness.now, |_, _| {
                std::future::ready(Err::<(), _>(
                    error
                        .take()
                        .expect("must not repeat an uncertain publication"),
                ))
            })
            .await;
        assert_eq!(result.unwrap_err().to_string(), expected);
        assert_eq!(harness.stored(&current.id).await, current);
    }
}
