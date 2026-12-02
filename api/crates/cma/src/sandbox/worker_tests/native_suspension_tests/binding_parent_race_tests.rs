//! The parent changes inside the current reserved adoption/status attempt.
use super::*;

#[tokio::test(start_paused = true)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn due_reserved_status_proof_preserves_concurrent_parent_revision_and_children() {
    let mut unprotected = Vec::new();
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    for boundary in [false, true] {
        let clock = Arc::new(ProviderClock::default());
        clock.freeze();
        let (client, name, store) = database().await;
        let store = Arc::new(store);
        let now = SystemTime::now();
        let (active, provider, homes, config) = seed_binding(&store, now).await;
        let mut agent = lifecycle_queue_tests::ready_agent(&active, now);
        agent.conversation.runtime_generation = Some(1);
        store.create_agent(agent.clone()).await.unwrap();
        let original_homes = homes.inventory().await.unwrap();
        let calls = provider.calls.snapshot();
        let permits = Arc::new(Semaphore::new(1));
        let fired = Arc::new(AtomicBool::new(false));
        let observed = fired.clone();
        let mut changed = active.clone();
        changed.revision += 1;
        changed.name = "concurrent parent revision".into();
        let newer = changed.clone();
        let expected_revision = active.revision;
        let writer = store.clone();
        let hook: StatusHook = Arc::new(move |point| {
            let store = writer.clone();
            let newer = newer.clone();
            let observed = observed.clone();
            Box::pin(async move {
                if point == boundary && !observed.swap(true, Ordering::SeqCst) {
                    store.save_sandbox(expected_revision, newer).await.unwrap();
                }
            })
        });
        let backend = SlowBackend {
            inner: provider.clone(),
            adoption: Duration::from_secs(3),
            status: Duration::from_secs(3),
            clock: clock.clone(),
            permits: permits.clone(),
            status_hook: Some(hook),
        };
        let adapter =
            Arc::new(CodexAdapter::with_backend(backend, config).with_home_volumes(homes.clone()));
        let reconciler = SandboxReconciler::new(
            store.clone(),
            adapter,
            Arc::new(harness.policy.clone()),
            "test".into(),
        );
        // The first five-second attempt expires before either fault hook.
        assert!(reconciler.run_due(now).await.unwrap());
        assert!(!fired.load(Ordering::SeqCst));
        assert!(reconciler.binding_is_held(&active.id));
        advance_retry_backoff().await;
        assert!(!reconciler.run_due(now).await.unwrap());
        assert!(!fired.load(Ordering::SeqCst));
        let started = tokio::time::Instant::now();
        assert!(!reconciler.run_due(now).await.unwrap());
        assert_elapsed(started, 6);
        assert!(fired.load(Ordering::SeqCst));
        assert_eq!(permits.available_permits(), 1);
        assert_eq!(
            store.get_sandbox(&active.id).await.unwrap(),
            Some(changed.clone())
        );
        let held = reconciler.binding_is_held(&active.id);
        // Finish the retained cleanup tail while the raced binding is held.
        assert!(reconciler.run_due(now).await.unwrap());
        assert_eq!(homes.inventory().await.unwrap(), original_homes);
        assert_eq!(provider.calls.snapshot(), calls);
        assert!(harness.actions.snapshot().is_empty());
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
        assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(changed));
        if !held || !reconciler.binding_is_held(&active.id) {
            unprotected.push(boundary);
        }
        client.database(&name).drop().await.unwrap();
    }
    assert!(
        unprotected.is_empty(),
        "parent revision raced status but protection was cleared (after response): {unprotected:?}"
    );
}
