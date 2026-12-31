use super::*;
use crate::agent_manager::shard_router::DispatchFixture;
use crate::sandbox::worker::fenced_timeout::{OperationResource, QuiescenceTarget};
use crate::sandbox::worker_tests::harness::Harness;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

#[derive(Default)]
struct Pages {
    scanned: AtomicUsize,
    refused: AtomicUsize,
    executed: AtomicUsize,
    released: AtomicUsize,
    superseded: bool,
    claim_error: bool,
    execution_error: bool,
    first_row_error: bool,
    first_row_delay: Option<Duration>,
    ready_claim_at: Mutex<Option<tokio::time::Instant>>,
    expected_now: Option<SystemTime>,
}

#[async_trait::async_trait]
impl ScopedSandboxOperations for Pages {
    async fn next_due_page(
        &self,
        _: &DispatchRouting,
        revision: u64,
        _: i64,
    ) -> Result<Option<SandboxDuePage>, SandboxStoreError> {
        let page = self.scanned.fetch_add(1, Ordering::Relaxed);
        let (ids, next) = match page {
            0 => (
                (0..crate::sandbox::worker::WORK_BATCH_SIZE)
                    .map(|i| format!("sandbox-unavailable-{i:02}"))
                    .collect(),
                Some(ScopedCursor {
                    placement_revision: revision,
                    after: (1, SandboxId("sandbox-unavailable-49".into())),
                }),
            ),
            1 => (vec!["sandbox-ready".into()], None),
            _ => panic!("sweep continued after the final page"),
        };
        let candidates = ids
            .into_iter()
            .map(|id| ScopedCandidate {
                shard_id: layer2_core::sandbox_shard_id(&id),
                sandbox_id: SandboxId(id.clone()),
                id: SandboxId(id),
                placement_revision: revision,
            })
            .collect();
        Ok(Some(DuePage { candidates, next }))
    }

    async fn claim_in(
        &self,
        _: &DispatchRouting,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<SandboxId>,
        now: SystemTime,
        expected_operation: Option<&str>,
    ) -> Result<Option<ScopedSandboxClaim>, SandboxStoreError> {
        assert!(expected_operation.is_none());
        if let Some(expected) = self.expected_now {
            assert_eq!(now, expected);
        }
        if self.claim_error {
            return Err(SandboxStoreError::Corrupt("stored claim is invalid".into()));
        }
        if self.first_row_error && candidate.id.as_str() == "sandbox-unavailable-00" {
            return Err(SandboxStoreError::Unavailable("first claim failed".into()));
        }
        if let Some(delay) = self
            .first_row_delay
            .filter(|_| candidate.id.as_str() == "sandbox-unavailable-00")
        {
            tokio::time::sleep(delay).await;
        }
        if candidate.id.as_str() != "sandbox-ready" {
            self.refused.fetch_add(1, Ordering::Relaxed);
            return Ok(None);
        }
        *self.ready_claim_at.lock().unwrap() = Some(tokio::time::Instant::now());
        Ok(Some(ScopedSandboxClaim {
            authority: None,
            context: OperationContext {
                sandbox_id: candidate.id.clone(),
                resource: OperationResource::Sandbox,
                lease: ActiveOpLease::successor(
                    None,
                    "fixture-revive".into(),
                    MajorOpKind::ReviveSandbox,
                    scope.member_instance_id.into(),
                    1,
                )
                .unwrap(),
                owner_epoch: 1,
                runtime_generation: 1,
                attempt: 0,
                quiescence_target: QuiescenceTarget::Allocation {
                    allocation_id: "fixture-allocation".into(),
                    claim: None,
                    controller: None,
                },
            },
        }))
    }

    async fn execute_claimed(
        &self,
        _: &SandboxWorker,
        claim: &ScopedSandboxClaim,
        now: SystemTime,
    ) -> Result<Outcome, SandboxStoreError> {
        if let Some(expected) = self.expected_now {
            assert_eq!(now, expected);
        }
        assert_eq!(claim.context.sandbox_id.as_str(), "sandbox-ready");
        self.executed.fetch_add(1, Ordering::Relaxed);
        if self.execution_error {
            return Err(SandboxStoreError::Conflict);
        }
        if self.superseded {
            return Ok(Outcome::Superseded);
        }
        Ok(Outcome::Published)
    }

    async fn release_displaced_claim(
        &self,
        _: &DispatchRouting,
        _: &ScopedSandboxClaim,
        _: &ScopedCandidate<SandboxId>,
    ) {
        self.released.fetch_add(1, Ordering::Relaxed);
    }
}

#[tokio::test(start_paused = true)]
async fn single_manager_claims_the_next_sandbox_after_a_delayed_first_page() {
    let worker = Harness::new(Vec::new(), 0, Duration::ZERO).await.worker;
    let delay = Duration::from_secs(1);
    let pages = Arc::new(Pages {
        first_row_delay: Some(delay),
        ..Pages::default()
    });
    assert!(worker.scoped_operations.set(pages.clone()).is_ok());
    let started = tokio::time::Instant::now();
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &DispatchRouting::fixture())
            .await
            .unwrap(),
        1
    );
    assert!(*pages.ready_claim_at.lock().unwrap() >= Some(started + delay));
    assert_eq!(pages.executed.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn due_sweep_continues_after_one_sandbox_returns_a_store_error() {
    let worker = Harness::new(Vec::new(), 0, Duration::ZERO).await.worker;
    let pages = Arc::new(Pages {
        first_row_error: true,
        ..Pages::default()
    });
    assert!(worker.scoped_operations.set(pages.clone()).is_ok());
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &DispatchRouting::fixture())
            .await,
        Err(SandboxStoreError::Unavailable("first claim failed".into())),
    );
    assert_eq!(pages.executed.load(Ordering::Relaxed), 1);
    assert_eq!(pages.scanned.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn diagnostics_preserve_errors_at_the_scoped_claim_and_execution_boundaries() {
    use crate::sandbox::lifecycle_failure::{CauseClass, Origin};
    for (claim_error, execution_error, origin, class, expected) in [
        (
            true,
            false,
            Origin::Claim,
            CauseClass::StoredDataInvalid,
            SandboxStoreError::Corrupt("stored claim is invalid".into()),
        ),
        (
            false,
            true,
            Origin::Execute,
            CauseClass::StoreConflict,
            SandboxStoreError::Conflict,
        ),
    ] {
        let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let pages = Arc::new(Pages {
            claim_error,
            execution_error,
            expected_now: Some(now),
            ..Pages::default()
        });
        assert!(harness.worker.scoped_operations.set(pages.clone()).is_ok());
        let failure = harness
            .worker
            .run_one_diagnostic(&SandboxId("sandbox-ready".into()), now)
            .await
            .unwrap_err();
        assert_eq!(failure.observation.origin, origin);
        assert_eq!(failure.observation.cause_class, class);
        assert_eq!(failure.into_compatibility(), expected);
        assert_eq!(
            pages.executed.load(Ordering::Relaxed),
            usize::from(execution_error)
        );
    }
}

#[tokio::test]
async fn unavailable_first_page_does_not_hide_claimable_sandbox() {
    let worker = Harness::new(Vec::new(), 0, Duration::ZERO).await.worker;
    let pages = Arc::new(Pages::default());
    assert!(worker.scoped_operations.set(pages.clone()).is_ok());
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &DispatchRouting::fixture())
            .await
            .unwrap(),
        1
    );
    assert_eq!(pages.scanned.load(Ordering::Relaxed), 2);
    assert_eq!(
        pages.refused.load(Ordering::Relaxed),
        usize::from(super::super::WORK_BATCH_SIZE)
    );
}

#[tokio::test]
async fn superseded_execution_releases_displaced_claim() {
    let worker = Harness::new(Vec::new(), 0, Duration::ZERO).await.worker;
    let pages = Arc::new(Pages {
        superseded: true,
        ..Pages::default()
    });
    assert!(worker.scoped_operations.set(pages.clone()).is_ok());
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &DispatchRouting::fixture())
            .await
            .unwrap(),
        0
    );
    assert_eq!(pages.executed.load(Ordering::Relaxed), 1);
    assert_eq!(pages.released.load(Ordering::Relaxed), 1);
}
