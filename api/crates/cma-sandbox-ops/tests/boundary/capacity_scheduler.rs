use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex as StdMutex,
};

use layer2_core::{
    sandbox::agent_capacity_recovery::{ports::RecoveryError, state::RecoveryRequest},
    AgentId,
};
use std::time::SystemTime;
use tokio::sync::Semaphore;

use cma_sandbox_ops::{
    capacity_scheduler::{AcceptedRecovery, CapacityRecoverySweep, RecoveryPage},
    capacity_scheduler_rules::{
        capacity_recovery_claims, capacity_recovery_counts, capacity_recovery_lane,
        capacity_recovery_page, capacity_sweep_action, recorded_capacity_completion,
        CapacitySweepAction, RecoveryLane,
    },
};

struct Probe {
    requests: Vec<RecoveryRequest>,
    streams: StdMutex<Vec<RecoveryLane>>,
    cursor_reads: StdMutex<Vec<(RecoveryLane, Option<u64>)>>,
    return_cursors: AtomicBool,
    attempts: StdMutex<Vec<RecoveryRequest>>,
    fail_discovery: AtomicBool,
    installed: AtomicBool,
    installation_checks: AtomicUsize,
    block: AtomicBool,
    release: Semaphore,
    active: AtomicUsize,
    peak: AtomicUsize,
}

impl Probe {
    fn new(count: usize) -> Arc<Self> {
        Arc::new(Self {
            requests: (0..count)
                .map(|i| RecoveryRequest {
                    agent_id: AgentId(format!("agt_recovery_scheduler_{i}")),
                    creation_key: format!("original-{i}"),
                    creation_fingerprint: "a".repeat(64),
                    failure_seq: 3,
                    requested_at: "2026-11-11T00:00:00Z".into(),
                })
                .collect(),
            streams: StdMutex::new(Vec::new()),
            cursor_reads: StdMutex::new(Vec::new()),
            return_cursors: AtomicBool::new(false),
            attempts: StdMutex::new(Vec::new()),
            fail_discovery: AtomicBool::new(false),
            installed: AtomicBool::new(true),
            installation_checks: AtomicUsize::new(0),
            block: AtomicBool::new(false),
            release: Semaphore::new(0),
            active: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
        })
    }

    fn sweep(self: &Arc<Self>) -> Arc<CapacityRecoverySweep<u64>> {
        Arc::new(CapacityRecoverySweep::new(self.clone()))
    }
}

struct Active<'a>(&'a Probe);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl AcceptedRecovery<u64> for Probe {
    async fn installed(&self) -> Result<bool, RecoveryError> {
        self.installation_checks.fetch_add(1, Ordering::SeqCst);
        Ok(self.installed.load(Ordering::SeqCst))
    }

    async fn discover(
        &self,
        lane: RecoveryLane,
        after: Option<&u64>,
        _: &str,
    ) -> Result<RecoveryPage<u64>, RecoveryError> {
        self.streams.lock().unwrap().push(lane);
        self.cursor_reads
            .lock()
            .unwrap()
            .push((lane, after.copied()));
        if self.fail_discovery.swap(false, Ordering::SeqCst) {
            return Err(RecoveryError::Unavailable);
        }
        Ok(RecoveryPage {
            requests: self.requests.clone(),
            next: self
                .return_cursors
                .load(Ordering::SeqCst)
                .then_some(match lane {
                    RecoveryLane::Admitted => 11,
                    RecoveryLane::ExpiredLease => 22,
                }),
        })
    }

    async fn run(&self, request: &RecoveryRequest) -> Result<bool, RecoveryError> {
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(active, Ordering::SeqCst);
        let _active = Active(self);
        self.attempts.lock().unwrap().push(request.clone());
        if self.block.load(Ordering::SeqCst) {
            self.release.acquire().await.unwrap().forget();
        }
        if request.agent_id.as_str().ends_with("_0") {
            Err(RecoveryError::Conflict)
        } else {
            Ok(true)
        }
    }
}

#[tokio::test]
async fn refusal_is_isolated_and_one_page_is_retained_until_consumed() {
    let probe = Probe::new(32);
    let sweep = probe.sweep();
    let now = SystemTime::now();
    let mut completed = 0;
    for _ in 0..16 {
        completed += sweep.run_due(now).await.unwrap();
    }
    assert_eq!(completed, 31);
    assert_eq!(*probe.attempts.lock().unwrap(), probe.requests);
    assert_eq!(*probe.streams.lock().unwrap(), [RecoveryLane::Admitted]);
    sweep.run_due(now).await.unwrap();
    assert_eq!(
        *probe.streams.lock().unwrap(),
        [RecoveryLane::Admitted, RecoveryLane::ExpiredLease]
    );
}

#[tokio::test]
async fn overlapping_sweeps_never_exceed_two_claims_or_drop_the_queue() {
    let probe = Probe::new(4);
    probe.block.store(true, Ordering::SeqCst);
    let sweep = probe.sweep();
    let running = {
        let sweep = sweep.clone();
        tokio::spawn(async move { sweep.run_due(SystemTime::now()).await })
    };
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while probe.active.load(Ordering::SeqCst) < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(sweep.run_due(SystemTime::now()).await.unwrap(), 0);
    assert_eq!(probe.attempts.lock().unwrap().len(), 2);
    probe.block.store(false, Ordering::SeqCst);
    probe.release.add_permits(2);
    assert_eq!(running.await.unwrap().unwrap(), 1);
    assert_eq!(sweep.run_due(SystemTime::now()).await.unwrap(), 2);
    assert_eq!(probe.attempts.lock().unwrap().len(), 4);
    assert_eq!(probe.peak.load(Ordering::SeqCst), 2);
    assert_eq!(probe.active.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn oversized_discovery_refuses_before_executing_any_candidate() {
    let probe = Probe::new(33);
    assert!(matches!(
        probe.sweep().run_due(SystemTime::now()).await,
        Err(RecoveryError::InvalidEvidence)
    ));
    assert!(probe.attempts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn failed_discovery_does_not_starve_the_other_lane() {
    let probe = Probe::new(2);
    probe.fail_discovery.store(true, Ordering::SeqCst);
    let sweep = probe.sweep();
    assert!(matches!(
        sweep.run_due(SystemTime::now()).await,
        Err(RecoveryError::Unavailable)
    ));
    assert_eq!(sweep.run_due(SystemTime::now()).await.unwrap(), 1);
    assert_eq!(
        *probe.streams.lock().unwrap(),
        [RecoveryLane::Admitted, RecoveryLane::ExpiredLease]
    );
}

#[tokio::test]
async fn restart_rediscovers_exact_original_requests_without_new_admission() {
    let probe = Probe::new(2);
    for _ in 0..2 {
        assert_eq!(probe.sweep().run_due(SystemTime::now()).await.unwrap(), 1);
    }
    let attempts = probe.attempts.lock().unwrap();
    assert_eq!(&attempts[..2], &attempts[2..]);
    for (original, retry) in attempts[..2].iter().zip(&attempts[2..]) {
        assert_eq!(original.key().unwrap(), retry.key().unwrap());
    }
}

#[tokio::test]
async fn cancellation_drops_only_local_hints_and_leaves_no_running_claim_task() {
    let probe = Probe::new(3);
    probe.block.store(true, Ordering::SeqCst);
    let sweep = probe.sweep();
    let task = {
        let sweep = sweep.clone();
        tokio::spawn(async move { sweep.run_due(SystemTime::now()).await })
    };
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while probe.active.load(Ordering::SeqCst) < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(probe.active.load(Ordering::SeqCst), 0);
    probe.block.store(false, Ordering::SeqCst);
    assert_eq!(probe.sweep().run_due(SystemTime::now()).await.unwrap(), 1);
    let attempts = probe.attempts.lock().unwrap();
    assert_eq!(&attempts[..2], &attempts[2..]);
}

#[tokio::test]
async fn schema_absence_defers_reads_but_later_installation_is_observed() {
    let probe = Probe::new(2);
    probe.installed.store(false, Ordering::SeqCst);
    let sweep = probe.sweep();
    assert_eq!(sweep.run_due(SystemTime::now()).await.unwrap(), 0);
    assert!(probe.streams.lock().unwrap().is_empty());
    assert!(probe.attempts.lock().unwrap().is_empty());
    probe.installed.store(true, Ordering::SeqCst);
    assert_eq!(sweep.run_due(SystemTime::now()).await.unwrap(), 1);
    assert_eq!(sweep.run_due(SystemTime::now()).await.unwrap(), 1);
    assert_eq!(probe.installation_checks.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn independent_cursors_advance_with_their_original_lane() {
    let probe = Probe::new(2);
    probe.return_cursors.store(true, Ordering::SeqCst);
    let sweep = probe.sweep();
    let now = SystemTime::now();
    assert_eq!(sweep.run_due(now).await.unwrap(), 1);
    assert_eq!(sweep.run_due(now).await.unwrap(), 1);
    assert_eq!(sweep.run_due(now).await.unwrap(), 1);
    assert_eq!(sweep.run_due(now).await.unwrap(), 1);
    assert_eq!(
        *probe.cursor_reads.lock().unwrap(),
        [
            (RecoveryLane::Admitted, None),
            (RecoveryLane::ExpiredLease, None),
            (RecoveryLane::Admitted, Some(11)),
            (RecoveryLane::ExpiredLease, Some(22)),
        ]
    );
}

#[test]
fn capacity_recovery_lane_rule() {
    assert_eq!(
        capacity_recovery_lane(false),
        (RecoveryLane::Admitted, 0, true)
    );
    assert_eq!(
        capacity_recovery_lane(true),
        (RecoveryLane::ExpiredLease, 1, false)
    );
}

#[test]
fn capacity_sweep_action_rule() {
    use CapacitySweepAction::*;
    assert_eq!(capacity_sweep_action(false, 0), WaitForSchema);
    assert_eq!(capacity_sweep_action(false, 2), WaitForSchema);
    assert_eq!(capacity_sweep_action(true, 0), Discover);
    assert_eq!(capacity_sweep_action(true, 2), Drain);
}

#[test]
fn capacity_recovery_page_rule() {
    assert!(capacity_recovery_page(0));
    assert!(capacity_recovery_page(32));
    assert!(!capacity_recovery_page(33));
    assert!(!capacity_recovery_page(usize::MAX));
}

#[test]
fn capacity_recovery_claims_rule() {
    for (queued, expected) in [(0, 0), (1, 1), (2, 2), (32, 2), (usize::MAX, 2)] {
        assert_eq!(capacity_recovery_claims(queued), expected);
    }
}

#[test]
fn recorded_capacity_completion_rule() {
    assert!(recorded_capacity_completion(Some(true)));
    assert!(!recorded_capacity_completion(Some(false)));
    assert!(!recorded_capacity_completion(None));
}

#[test]
fn capacity_recovery_counts_rule() {
    assert_eq!(capacity_recovery_counts(Ok(true)), (1, 0));
    assert_eq!(capacity_recovery_counts(Ok(false)), (0, 0));
    assert_eq!(capacity_recovery_counts(Err(())), (0, 1));
}

#[test]
fn counts_only_recorded_completed_capacity_work() {
    use cma_sandbox_ops::capacity_scheduler_commit::counts_recorded_completion;
    use layer2_core::sandbox::agent_capacity_recovery::{
        ports::CommitOutcome, state::RecoveryPhase,
    };

    let (_, work) = super::capacity_recovery::recovery_fixture();
    for (phase, expected) in [
        (RecoveryPhase::Admitted, false),
        (RecoveryPhase::Attaching, false),
        (RecoveryPhase::Superseded, false),
        (RecoveryPhase::Completed, true),
    ] {
        let mut recorded = work.clone();
        recorded.phase = phase;
        assert_eq!(
            counts_recorded_completion(CommitOutcome::Recorded(recorded)),
            expected
        );
    }
    assert!(!counts_recorded_completion(CommitOutcome::KnownAbort));
    assert!(!counts_recorded_completion(CommitOutcome::Unknown));
}
