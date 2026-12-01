use super::*;
use layer3_adapter::{ReleasedRuntime, StaleReleasedRuntime};
use std::sync::Mutex;

#[derive(Debug)]
struct RefreshingRelease {
    cached: Mutex<ReleasedRuntime>,
    durable: ReleasedRuntime,
}

#[async_trait::async_trait]
impl ReleasedRuntimeSource for RefreshingRelease {
    fn snapshot(&self) -> ReleasedRuntime {
        self.cached.lock().unwrap().clone()
    }

    fn require_current(&self, release: &ReleasedRuntime) -> Result<(), StaleReleasedRuntime> {
        if self.snapshot() == *release {
            Ok(())
        } else {
            Err(StaleReleasedRuntime)
        }
    }

    async fn refresh_after_stale(&self) {
        *self.cached.lock().unwrap() = self.durable.clone();
    }
}

#[tokio::test]
async fn retry_refuses_a_new_release_discovered_by_the_admission_fence() {
    let (store, id) = stalled_reopen_fixture();
    let store = Arc::new(store);
    let before = store
        .unpublished_runtime_recovery_snapshot(&id)
        .await
        .unwrap();
    before.validate().unwrap();
    assert_eq!(
        before.sandbox.in_flight_operation().unwrap().op_kind,
        MajorOpKind::ReviveSandbox
    );
    let cached = PinnedReleasedRuntime::new("image-v2", None).snapshot();
    let durable = ReleasedRuntime {
        revision: cached.revision + 1,
        agent: "image-v3".into(),
        ..cached.clone()
    };
    let release = Arc::new(RefreshingRelease {
        cached: Mutex::new(cached),
        durable: durable.clone(),
    });
    let verifier = Arc::new(CountingVerifier::default());
    let service = SandboxRuntimeUpdateService::with_released(store.clone(), release)
        .with_unpublished_recovery(verifier.clone());
    let caller = crate::Caller {
        subject: before.sandbox.owner.clone(),
        authorization: crate::Authorization::new([crate::Capability::UseOwnSandboxes]),
    };

    let confirmed = service.latest_version_for(&before.sandbox).unwrap();
    assert_eq!(
        service.retry_target(&before.sandbox, &confirmed),
        Some("image-v2")
    );
    store.lock().expected_recovery_release = Some(durable);
    assert!(matches!(
        service.request(&caller, &id, &confirmed).await,
        Err(crate::sandbox::SandboxRuntimeUpdateError::TargetChanged)
    ));
    assert_eq!(verifier.0.load(Ordering::SeqCst), 1);
    assert_eq!(
        service.latest_version_for(&before.sandbox).as_deref(),
        Some("image-v3")
    );
    assert_eq!(
        store
            .unpublished_runtime_recovery_snapshot(&id)
            .await
            .unwrap(),
        before
    );
    assert!(!store.lock().sandbox_events.contains_key(&id));

    let after = service.request(&caller, &id, "image-v3").await.unwrap();
    assert_eq!(after.admitted_runtime_update_target(), Some("image-v3"));
    assert_eq!(store.lock().sandbox_events[&id].len(), 1);
}
