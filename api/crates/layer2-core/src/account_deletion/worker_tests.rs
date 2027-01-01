use super::*;
use crate::SubjectId;
use async_trait::async_trait;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

const LEASE: Duration = Duration::from_secs(30);
const RETENTION: Duration = Duration::from_secs(86_400);

/// Effects that answer each step from a script, recording the steps they ran.
#[derive(Default)]
struct Scripted {
    answers: Mutex<VecDeque<Result<StepOutcome, ErasureFailure>>>,
    ran: Mutex<Vec<ErasureStep>>,
    completed: Mutex<Vec<AccountDeletionId>>,
}

impl Scripted {
    fn new(answers: Vec<Result<StepOutcome, ErasureFailure>>) -> Arc<Self> {
        Arc::new(Self {
            answers: Mutex::new(answers.into()),
            ran: Mutex::default(),
            completed: Mutex::default(),
        })
    }
}

#[async_trait]
impl AccountErasureEffects for Scripted {
    async fn run(
        &self,
        _: &AccountDeletion,
        step: ErasureStep,
    ) -> Result<StepOutcome, ErasureFailure> {
        self.ran.lock().unwrap().push(step);
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .expect("an answer for every step run")
    }
    async fn completed(&self, deletion: &AccountDeletion) {
        assert_eq!(deletion.status, AccountDeletionStatus::Completed);
        self.completed.lock().unwrap().push(deletion.id.clone());
    }
}

fn inventoried(name: &str, inventory: &ErasureInventory) -> Result<StepOutcome, ErasureFailure> {
    Ok(StepOutcome::Inventoried {
        counts: BTreeMap::from([(name.to_owned(), 1)]),
        inventory: inventory.clone(),
        checkpoint: None,
    })
}

fn clean_residue() -> ResidueReport {
    ResidueReport {
        keys: KeyReceipt {
            remaining: 0,
            empty_at: Some(crate::now_rfc3339()),
        },
        ..ResidueReport::default()
    }
}

/// The full successful script: one answer per step of `ERASURE_ORDER`.
fn every_step(id: &AccountDeletionId) -> Vec<Result<StepOutcome, ErasureFailure>> {
    let inventory = ErasureInventory {
        sandboxes: vec!["sbx_owned".into()],
        counts: BTreeMap::from([("sandboxes".to_owned(), 1)]),
        ..ErasureInventory::default()
    };
    vec![
        Ok(StepOutcome::Inventoried {
            counts: inventory.counts.clone(),
            inventory: inventory.clone(),
            checkpoint: Some(ErasureCheckpoint("inventory-progress".into())),
        }),
        inventoried("sandboxes", &inventory),
        inventoried("homes", &inventory),
        inventoried("records", &inventory),
        inventoried("objects", &inventory),
        inventoried("keys", &inventory),
        Ok(StepOutcome::Verified {
            residue: clean_residue(),
            checkpoint: Some(ErasureCheckpoint(
                serde_json::to_string(&ErasureCompletionEvidence {
                    receipt_id: id.as_str().to_owned(),
                    sandbox_ids_sha256: "a".repeat(64),
                    started_at_ms: 1_000,
                    deadline_at_ms: 121_000,
                    deadline_reached_at_ms: 121_000,
                    qualified_minimum_ms: 120_000,
                    fence_recheck_new_rows: 0,
                })
                .unwrap(),
            )),
        }),
    ]
}

async fn requested(store: &MemoryAccountDeletionStore) -> AccountDeletion {
    store
        .request(&SubjectId::new("owner"), "erase", &crate::now_rfc3339())
        .await
        .unwrap()
}

fn worker(
    store: Arc<dyn AccountDeletionStore>,
    effects: Arc<dyn AccountErasureEffects>,
) -> AccountErasureWorker {
    AccountErasureWorker::new(store, effects, "replica-a", LEASE, RETENTION)
}

#[tokio::test]
async fn every_step_runs_in_order_and_completes_the_erasure() {
    let store = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = requested(&store).await;
    let effects = Scripted::new(every_step(&deletion.id));
    let worker = worker(store.clone(), effects.clone());
    for _ in ERASURE_ORDER {
        assert_eq!(
            worker.tick().await.unwrap(),
            ErasureTick::Committed(deletion.id.clone())
        );
    }
    assert_eq!(worker.tick().await.unwrap(), ErasureTick::Idle);
    assert_eq!(*effects.ran.lock().unwrap(), ERASURE_ORDER.to_vec());
    // The completion hook runs once, after the completing commit.
    assert_eq!(
        *effects.completed.lock().unwrap(),
        std::slice::from_ref(&deletion.id)
    );
    let done = store.get(&deletion.id).await.unwrap().unwrap();
    assert_eq!(done.status, AccountDeletionStatus::Completed);
    assert_eq!(done.step, ErasureStep::VerifyNoResidue);
    assert_eq!(
        done.steps.iter().map(|step| step.step).collect::<Vec<_>>(),
        ERASURE_ORDER.to_vec()
    );
    // The inventory step's census was recorded; completion keeps only counts.
    for (step, count) in done.steps.iter().take(6).zip([
        "sandboxes",
        "sandboxes",
        "homes",
        "records",
        "objects",
        "keys",
    ]) {
        assert_eq!(step.counts, BTreeMap::from([(count.to_owned(), 1)]));
    }
    assert_eq!(done.inventory.counts.get("sandboxes"), Some(&1));
    assert!(done.inventory.sandboxes.is_empty());
    assert!(done.subject.is_none() && done.completed_at.is_some());
    assert!(done.work.lease.is_none());
}

#[tokio::test]
async fn pending_defers_the_same_step_and_transient_failure_backs_off() {
    let store = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = requested(&store).await;
    let effects = Scripted::new(vec![
        Ok(StepOutcome::Progressed {
            inventory: deletion.inventory.clone(),
            retry_after: Duration::ZERO,
            checkpoint: None,
        }),
        Err(ErasureFailure::Transient {
            reason: ErasureFailureCode::Unavailable,
        }),
    ]);
    let worker = worker(store.clone(), effects.clone());
    let id = deletion.id.clone();
    assert_eq!(
        worker.tick().await.unwrap(),
        ErasureTick::Committed(id.clone())
    );
    let deferred = store.get(&id).await.unwrap().unwrap();
    assert_eq!(
        (deferred.step, deferred.status),
        (ErasureStep::Inventory, AccountDeletionStatus::Running)
    );
    assert!(deferred.work.lease.is_none() && deferred.steps.is_empty());
    assert_eq!(deferred.inventory, deletion.inventory);
    // Due again at once; the transient failure schedules a backoff.
    assert_eq!(
        worker.tick().await.unwrap(),
        ErasureTick::Committed(id.clone())
    );
    let retried = store.get(&id).await.unwrap().unwrap();
    assert_eq!(retried.work.attempts, 1);
    assert!(retried.work.ready_at > crate::now_rfc3339());
    assert_eq!(worker.tick().await.unwrap(), ErasureTick::Idle);
    assert_eq!(
        *effects.ran.lock().unwrap(),
        [ErasureStep::Inventory, ErasureStep::Inventory]
    );
}

#[tokio::test]
async fn bounded_progress_records_the_inventory_with_the_deferral() {
    let store = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = requested(&store).await;
    let inventory = ErasureInventory {
        triggers: vec!["trg_discovered".into()],
        ..ErasureInventory::default()
    };
    let effects = Scripted::new(vec![Ok(StepOutcome::Progressed {
        inventory: inventory.clone(),
        retry_after: Duration::ZERO,
        checkpoint: None,
    })]);
    worker(store.clone(), effects).tick().await.unwrap();
    let record = store.get(&deletion.id).await.unwrap().unwrap();
    assert_eq!(record.inventory, inventory);
    assert_eq!(record.step, ErasureStep::Inventory);
    assert!(record.work.lease.is_none() && record.steps.is_empty());
}

#[tokio::test]
async fn a_blocked_step_or_any_residue_stops_the_erasure() {
    let store = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = requested(&store).await;
    let blocked = Scripted::new(vec![Err(ErasureFailure::Blocked {
        reason: ErasureBlock::OwnerAuthorityUnavailable,
    })]);
    worker(store.clone(), blocked).tick().await.unwrap();
    let record = store.get(&deletion.id).await.unwrap().unwrap();
    assert_eq!(record.status, AccountDeletionStatus::Blocked);
    assert_eq!(record.block, Some(ErasureBlock::OwnerAuthorityUnavailable));

    let store = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = requested(&store).await;
    let mut script = every_step(&deletion.id);
    let mut residue = clean_residue();
    residue.records.insert("agents".into(), 2);
    residue.homes.push("home-1".into());
    *script.last_mut().unwrap() = Ok(StepOutcome::Verified {
        residue,
        checkpoint: None,
    });
    let worker = worker(store.clone(), Scripted::new(script));
    for _ in ERASURE_ORDER {
        worker.tick().await.unwrap();
    }
    let record = store.get(&deletion.id).await.unwrap().unwrap();
    assert_eq!(record.status, AccountDeletionStatus::Blocked);
    assert_eq!(
        record.block,
        Some(ErasureBlock::ResidueFound {
            classes: vec!["agents".into(), "homes".into()]
        })
    );
    assert!(record.completed_at.is_none());
}

include!("worker_tests/verification_and_renewal.rs");

const HELD_CLAIM_AT: &str = "2026-01-01T00:00:00Z";

/// How a store call fails.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    /// Another replica's claim superseded the lease.
    Superseded,
    /// The claim arrives after its lease has already expired.
    ExpiredClaim,
    /// The transition committed, but its acknowledgement was lost.
    AckLost,
    /// The transaction aborted, but the outcome was reported as unknown.
    Aborted,
    /// A different transition from the same revision won, then the outcome
    /// was reported as unknown.
    Competing,
    /// The receipt matches, but a different checkpoint was written.
    CompetingCheckpoint,
}

/// A memory store with a scripted claim or commit fault.
struct Faulty(Arc<MemoryAccountDeletionStore>, Fault);

#[async_trait]
impl AccountDeletionStore for Faulty {
    async fn replay(
        &self,
        subject: &SubjectId,
        key: &str,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        self.0.replay(subject, key).await
    }
    async fn request(
        &self,
        subject: &SubjectId,
        key: &str,
        at: &str,
    ) -> Result<AccountDeletion, AccountDeletionError> {
        self.0.request(subject, key, at).await
    }
    async fn active(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        self.0.active(subject).await
    }
    async fn latest(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        self.0.latest(subject).await
    }
    async fn get(
        &self,
        id: &AccountDeletionId,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        self.0.get(id).await
    }
    async fn claim_due(
        &self,
        holder: &str,
        now: &str,
        lease: Duration,
    ) -> Result<Option<AccountDeletion>, AccountDeletionError> {
        let claimed_at = if self.1 == Fault::ExpiredClaim {
            HELD_CLAIM_AT
        } else {
            now
        };
        self.0.claim_due(holder, claimed_at, lease).await
    }
    async fn committed(
        &self,
        intended: &AccountDeletion,
        checkpoint: Option<&ErasureCheckpoint>,
    ) -> Result<bool, AccountDeletionError> {
        self.0.committed(intended, checkpoint).await
    }

    async fn commit(
        &self,
        deletion: AccountDeletion,
        events: Vec<ErasureEvent>,
        expected: u64,
        token: Option<&str>,
        checkpoint: Option<ErasureCheckpoint>,
    ) -> Result<(), AccountDeletionError> {
        match self.1 {
            Fault::ExpiredClaim => panic!("an expired claim must not commit an effect"),
            Fault::Superseded => return Err(AccountDeletionError::StaleFence),
            Fault::AckLost => {
                self.0
                    .commit(deletion, events, expected, token, checkpoint)
                    .await?;
            }
            Fault::Aborted => {}
            Fault::CompetingCheckpoint => {
                self.0
                    .commit(
                        deletion,
                        events,
                        expected,
                        token,
                        Some(ErasureCheckpoint("different-progress".into())),
                    )
                    .await?;
            }
            Fault::Competing => {
                let mut competing = deletion;
                competing.inventory.sandboxes.push("sbx_competing".into());
                self.0
                    .commit(competing, events, expected, token, checkpoint)
                    .await?;
            }
        }
        Err(AccountDeletionError::RecoveryRequired)
    }
}

#[tokio::test]
async fn an_unknown_commit_counts_only_when_its_exact_transition_is_durable() {
    for (fault, expected) in [
        (Fault::AckLost, true),
        (Fault::Aborted, false),
        (Fault::Competing, false),
    ] {
        let memory = Arc::new(MemoryAccountDeletionStore::default());
        let deletion = requested(&memory).await;
        let worker = worker(
            Arc::new(Faulty(memory.clone(), fault)),
            Scripted::new(every_step(&deletion.id)),
        );
        let tick = worker.tick().await.unwrap();
        let record = memory.get(&deletion.id).await.unwrap().unwrap();
        if expected {
            assert_eq!(tick, ErasureTick::Committed(deletion.id.clone()));
            assert_eq!(record.step, ErasureStep::RetireSandboxes);
        } else {
            assert_eq!(tick, ErasureTick::Lost(deletion.id.clone()));
            assert_ne!(
                record.inventory.sandboxes,
                vec!["sbx_owned".to_owned()],
                "a lost transition is never taken for the intended one"
            );
        }
    }
}

include!("worker_tests/checkpoint_readback.rs");

#[tokio::test]
async fn a_lost_lease_commits_nothing() {
    let memory = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = requested(&memory).await;
    let store = Arc::new(Faulty(memory.clone(), Fault::Superseded));
    let worker = worker(store, Scripted::new(every_step(&deletion.id)));
    assert_eq!(
        worker.tick().await.unwrap(),
        ErasureTick::Lost(deletion.id.clone())
    );
    let record = memory.get(&deletion.id).await.unwrap().unwrap();
    assert_eq!(record.step, ErasureStep::Inventory);
    assert!(record.steps.is_empty() && record.inventory == ErasureInventory::default());
}

/// Effects that never finish, so only lease renewal keeps the claim.
struct Stalled;

#[async_trait]
impl AccountErasureEffects for Stalled {
    async fn run(
        &self,
        _: &AccountDeletion,
        _: ErasureStep,
    ) -> Result<StepOutcome, ErasureFailure> {
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn a_long_step_renews_its_lease_and_abandons_it_once_superseded() {
    let memory = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = requested(&memory).await;
    let store = Arc::new(Faulty(memory.clone(), Fault::Superseded));
    let worker = AccountErasureWorker::new(store, Arc::new(Stalled), "replica-a", LEASE, RETENTION);
    // The first renewal is refused, so the stalled step is abandoned.
    assert_eq!(
        worker.tick().await.unwrap(),
        ErasureTick::Lost(deletion.id.clone())
    );
}

#[tokio::test(start_paused = true)]
async fn run_stops_when_shutdown_resolves() {
    let store = Arc::new(MemoryAccountDeletionStore::default());
    let worker = worker(store, Scripted::new(Vec::new()));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let running = tokio::spawn(async move {
        worker
            .run(Duration::from_secs(1), async {
                let _ = stopped.await;
            })
            .await
    });
    tokio::time::sleep(Duration::from_secs(5)).await;
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("run returns after shutdown")
        .unwrap();
}

#[tokio::test]
async fn a_refusal_after_partial_progress_blocks_and_keeps_that_progress() {
    let store = Arc::new(MemoryAccountDeletionStore::default());
    let deletion = requested(&store).await;
    let progressed = ErasureInventory {
        pending_key_ids: vec!["key_discovered".into()],
        ..ErasureInventory::default()
    };
    let worker = worker(
        store.clone(),
        Scripted::new(vec![Ok(StepOutcome::Refused {
            inventory: progressed.clone(),
            reason: ErasureBlock::CorruptRecord {
                collection: "agents".into(),
            },
            checkpoint: None,
        })]),
    );
    assert_eq!(
        worker.tick().await.unwrap(),
        ErasureTick::Committed(deletion.id.clone())
    );
    let record = store.get(&deletion.id).await.unwrap().unwrap();
    assert_eq!(record.status, AccountDeletionStatus::Blocked);
    assert_eq!(
        record.block,
        Some(ErasureBlock::CorruptRecord {
            collection: "agents".into()
        })
    );
    assert_eq!(record.inventory, progressed);
}
