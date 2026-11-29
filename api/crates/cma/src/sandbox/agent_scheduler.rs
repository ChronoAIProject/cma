//! Bounded Agent work scheduling without a sweep-wide authentication barrier.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::AgentId;
use tokio::sync::{watch, Mutex as AsyncMutex, Notify};
use tokio::task::{Id, JoinHandle, JoinSet};
use tokio::time::{Instant, MissedTickBehavior};
use uuid::Uuid;

use super::agent_worker::{AgentWorker, ConnectionSweep, ScheduleOutcome};
use super::lifecycle_failure::{
    LifecycleAttempt, LifecycleTaskFailure, Origin, Phase, DISCOVERY_BATCH, DISCOVERY_DEADLINE,
};
#[path = "agent_scheduler_claim_retry.rs"]
mod claim_retry;
#[path = "agent_scheduler_completion.rs"]
mod completion;
#[path = "agent_scheduler_diagnostics.rs"]
mod diagnostics;

const SWEEP_INTERVAL: Duration = Duration::from_secs(1);
const RECONCILIATION_FALLBACK_INTERVAL: Duration = Duration::from_secs(30);
const MAX_CONCURRENT_AGENTS: usize = 50;
const DRAIN_TIMEOUT: Duration = Duration::from_secs(25);

pub(crate) struct AgentScheduler {
    budget: Arc<crate::background::BackgroundBudget>,
    worker: Arc<dyn AgentScheduleWork>,
    sweep_interval: Duration,
    concurrency: usize,
    drain_timeout: Duration,
    admitted: Arc<Notify>,
    parent_ready: Arc<Notify>,
    ownership_acquired: Arc<Notify>,
    event_driven_reconciliation: bool,
    resume_reconciliation: bool,
}

#[async_trait::async_trait]
trait AgentScheduleWork: Send + Sync {
    fn next_startup_probe(&self) -> Option<Instant> {
        None
    }

    async fn due(&self, now: SystemTime, limit: u16) -> Result<Vec<AgentId>, SandboxStoreError>;
    async fn reconcile(&self, now: SystemTime) -> Result<usize, SandboxStoreError>;
    async fn reconcile_slice(
        &self,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError>;
    async fn run_one(
        &self,
        id: &AgentId,
        now: SystemTime,
        attempt: &LifecycleAttempt,
    ) -> Result<ScheduleOutcome, LifecycleTaskFailure>;
}

#[async_trait::async_trait]
impl AgentScheduleWork for AgentWorker {
    fn next_startup_probe(&self) -> Option<Instant> {
        AgentWorker::next_startup_probe(self)
    }

    async fn due(&self, now: SystemTime, limit: u16) -> Result<Vec<AgentId>, SandboxStoreError> {
        layer2_core::diagnostic_context::DiagnosticContext::background("scheduler")
            .scope(self.due_work(now, limit))
            .await
    }

    async fn reconcile(&self, now: SystemTime) -> Result<usize, SandboxStoreError> {
        self.reconcile_connections(now).await
    }

    async fn reconcile_slice(
        &self,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        self.reconcile_connection_slice(now, sweep).await
    }

    async fn run_one(
        &self,
        id: &AgentId,
        now: SystemTime,
        attempt: &LifecycleAttempt,
    ) -> Result<ScheduleOutcome, LifecycleTaskFailure> {
        layer2_core::diagnostic_context::DiagnosticContext::background("agent_worker")
            .scope(AgentWorker::run_scheduled_outcome(self, id, now, attempt))
            .await
    }
}

impl AgentScheduler {
    pub(crate) fn new(worker: Arc<AgentWorker>, admitted: Arc<Notify>) -> Self {
        Self {
            budget: crate::background::shared(),
            worker,
            sweep_interval: SWEEP_INTERVAL,
            concurrency: MAX_CONCURRENT_AGENTS,
            drain_timeout: DRAIN_TIMEOUT,
            admitted,
            parent_ready: Arc::new(Notify::new()),
            ownership_acquired: Arc::new(Notify::new()),
            event_driven_reconciliation: false,
            resume_reconciliation: false,
        }
    }

    pub(crate) fn with_ownership_acquired_wake(mut self, wake: Arc<Notify>) -> Self {
        self.ownership_acquired = wake;
        self
    }

    pub(crate) fn with_event_driven_reconciliation(
        mut self,
        parent_ready: Arc<Notify>,
        enabled: bool,
    ) -> Self {
        self.parent_ready = parent_ready;
        self.event_driven_reconciliation = enabled;
        self
    }

    pub(crate) fn with_resumable_reconciliation(mut self, enabled: bool) -> Self {
        self.resume_reconciliation = enabled;
        self
    }

    #[cfg(test)]
    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        self.spawn_supervised(
            shutdown,
            crate::worker_supervision::Workers::new().get("agents"),
        )
    }

    pub(crate) fn spawn_supervised(
        self,
        shutdown: watch::Receiver<bool>,
        activity: crate::worker_supervision::Activity,
    ) -> JoinHandle<()> {
        let interval = self.sweep_interval;
        let drain_timeout = self.drain_timeout;
        let admitted = self.admitted;
        let parent_ready = self.parent_ready;
        let ownership_acquired = self.ownership_acquired;
        let event_driven_reconciliation = self.event_driven_reconciliation;
        let mut work = ScheduledWork::new(self.worker, self.concurrency, self.budget);
        if self.resume_reconciliation {
            work.reconciliation_sweep = Some(Arc::new(AsyncMutex::default()));
        }
        crate::worker_supervision::spawn(
            work,
            activity,
            shutdown,
            move |work, activity, mut shutdown| {
                let admitted = admitted.clone();
                let parent_ready = parent_ready.clone();
                let ownership_acquired = ownership_acquired.clone();
                Box::pin(async move {
                    work.activity = Some(activity.clone());
                    let telemetry = crate::telemetry::worker::Worker::start("agents");
                    let mut ticker = tokio::time::interval(interval);
                    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    let mut reconciliation_ticker =
                        tokio::time::interval(RECONCILIATION_FALLBACK_INTERVAL);
                    reconciliation_ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    loop {
                        activity.waiting(
                            interval,
                            if work.in_flight.len() >= work.concurrency {
                                "execution_slots"
                            } else if work.polling {
                                "discovery"
                            } else {
                                "idle_scan"
                            },
                        );
                        telemetry.heartbeat();
                        telemetry.queue(work.queued.len(), work.in_flight.len());
                        if *shutdown.borrow() {
                            break;
                        }
                        let startup_probe = work.worker.next_startup_probe();
                        let claim_retry = work
                            .has_execution_slot()
                            .then(|| work.claim_retries.next())
                            .flatten();
                        tokio::select! {
                            changed = shutdown.changed() => {
                                if changed.is_err() || *shutdown.borrow() {
                                    break;
                                }
                            }
                            result = work.tasks.join_next_with_id(), if !work.tasks.is_empty() => {
                                if let Some(result) = result {
                                    work.completed(result, (!*shutdown.borrow()).then_some(admitted.as_ref()));
                                }
                            }
                            _ = ticker.tick() => work.poll(!event_driven_reconciliation),
                            _ = reconciliation_ticker.tick(), if event_driven_reconciliation => {
                                work.reconcile();
                            }
                            _ = parent_ready.notified(), if event_driven_reconciliation => {
                                work.reconcile();
                            }
                            _ = ownership_acquired.notified(), if !work.reconciling => {
                                work.reconcile();
                            }
                            // Resume at the shared budget's next admission time,
                            // even when event-driven discovery has no new wake.
                            _ = tokio::time::sleep_until(work.reconciliation.next_run_at()),
                                if work.reconciliation_pending && !work.reconciling => work.reconcile(),
                            // Keep one coalesced hint through a full queue, full capacity,
                            // or an in-progress discovery that may predate the admission.
                            _ = admitted.notified(), if work.can_discover() => work.discover(),
                            _ = deadline_wake(startup_probe), if startup_probe.is_some() && work.can_discover() => work.discover(),
                            _ = deadline_wake(claim_retry), if claim_retry.is_some() => {},
                        }
                        if !*shutdown.borrow() {
                            work.fill_slots();
                        }
                        activity.scheduled();
                    }
                })
            },
            move |work| {
                Box::pin(async move {
                    if tokio::time::timeout(drain_timeout, async {
                        while let Some(result) = work.tasks.join_next_with_id().await {
                            work.completed(result, None);
                        }
                    })
                    .await
                    .is_err()
                    {
                        tracing::warn!(
                            pending = work.tasks.len(),
                            "agent scheduler drain timed out"
                        );
                        work.tasks.shutdown().await;
                    }
                })
            },
        )
    }
}

async fn deadline_wake(deadline: Option<Instant>) {
    if let Some(deadline) = deadline {
        tokio::time::sleep_until(deadline).await;
    }
}

enum TaskKind {
    Due,
    Reconcile,
    Agent(AgentId),
}

enum TaskOutput {
    Due(Vec<AgentId>),
    Completed(usize),
    Agent(ScheduleOutcome),
    Reconciled(bool),
}

type TaskResult = Result<TaskOutput, LifecycleTaskFailure>;

struct TaskMetadata {
    kind: TaskKind,
    attempt: LifecycleAttempt,
}

impl TaskMetadata {
    fn new(kind: TaskKind) -> Self {
        let (phase, agent) = match &kind {
            TaskKind::Due => (Phase::Discovery, None),
            TaskKind::Reconcile => (Phase::Reconciliation, None),
            TaskKind::Agent(id) => (Phase::Execution, Some(id)),
        };
        Self {
            attempt: LifecycleAttempt::new(phase, agent),
            kind,
        }
    }
}

#[derive(Clone, Copy)]
struct RediscoveryHint {
    id: Uuid,
    submitted: Instant,
}

struct ScheduledWork {
    activity: Option<crate::worker_supervision::Activity>,
    reconciliation: crate::background::BackgroundWork,
    reconciliation_sweep: Option<Arc<AsyncMutex<ConnectionSweep>>>,
    reconciliation_pending: bool,
    worker: Arc<dyn AgentScheduleWork>,
    concurrency: usize,
    tasks: JoinSet<TaskResult>,
    kinds: HashMap<Id, TaskMetadata>,
    in_flight: BTreeSet<AgentId>,
    queued: VecDeque<AgentId>,
    enqueued_at: Instant,
    queued_discovery_id: Option<Uuid>,
    pending_rediscovery: Option<RediscoveryHint>,
    claim_retries: claim_retry::ClaimRetries,
    polling: bool,
    reconciling: bool,
}

impl ScheduledWork {
    fn new(
        worker: Arc<dyn AgentScheduleWork>,
        concurrency: usize,
        budget: Arc<crate::background::BackgroundBudget>,
    ) -> Self {
        Self {
            activity: None,
            reconciliation: crate::background::BackgroundWork::new(
                budget,
                "agent_reconciliation",
                Duration::from_secs(30),
                SWEEP_INTERVAL,
            ),
            reconciliation_sweep: None,
            reconciliation_pending: false,
            worker,
            concurrency,
            tasks: JoinSet::new(),
            kinds: HashMap::new(),
            in_flight: BTreeSet::new(),
            queued: VecDeque::new(),
            enqueued_at: Instant::now(),
            queued_discovery_id: None,
            pending_rediscovery: None,
            claim_retries: claim_retry::ClaimRetries::default(),
            polling: false,
            reconciling: false,
        }
    }

    fn poll(&mut self, reconcile: bool) {
        if reconcile {
            self.reconcile();
        }
        self.discover();
    }

    fn reconcile(&mut self) {
        if !self.reconciling {
            let worker = Arc::clone(&self.worker);
            let reconciliation = self.reconciliation.clone();
            let sweep = self.reconciliation_sweep.clone();
            self.reconciliation_pending = sweep.is_some();
            let activity = self.activity.clone();
            let metadata = TaskMetadata::new(TaskKind::Reconcile);
            let attempt = metadata.attempt.clone();
            let task = self.tasks.spawn(async move {
                if let Some(sweep) = sweep {
                    return reconciliation
                        .run_resumable(|| async {
                            let _phase = activity.map(|activity| activity.reconciliation());
                            let mut sweep = sweep.lock().await;
                            worker.reconcile_slice(SystemTime::now(), &mut sweep).await
                        })
                        .await
                        .map(|completed| TaskOutput::Reconciled(completed == Some(true)))
                        .map_err(|error| attempt.store(Origin::Reconciliation, error));
                }
                reconciliation
                    .run(|| async {
                        let _phase = activity.map(|activity| activity.reconciliation());
                        worker.reconcile(SystemTime::now()).await
                    })
                    .await
                    .map(|completed| match completed {
                        Some(count) => TaskOutput::Completed(count),
                        None => TaskOutput::Reconciled(false),
                    })
                    .map_err(|error| attempt.store(Origin::Reconciliation, error))
            });
            self.kinds.insert(task.id(), metadata);
            self.reconciling = true;
        }
    }

    fn has_execution_slot(&self) -> bool {
        self.in_flight.len() < self.concurrency
    }

    fn can_discover(&self) -> bool {
        !self.polling && self.queued.is_empty() && self.has_execution_slot()
    }

    fn discover(&mut self) {
        if self.can_discover() {
            let worker = Arc::clone(&self.worker);
            let activity = self.activity.clone();
            let metadata = TaskMetadata::new(TaskKind::Due);
            let attempt = metadata.attempt.clone();
            let rediscovery_hint = self.pending_rediscovery.take();
            let task = self
                .tasks
                .spawn(DISCOVERY_BATCH.scope(attempt.id(), async move {
                    let started = Instant::now();
                    let result = crate::worker_supervision::discover(
                        activity,
                        worker.due(SystemTime::now(), MAX_PAGE_SIZE),
                        SandboxStoreError::Unavailable(DISCOVERY_DEADLINE.into()),
                    )
                    .await;
                    diagnostics::discovered(
                        &attempt,
                        started.elapsed(),
                        result.as_ref().ok().map(Vec::len),
                        rediscovery_hint
                            .map(|hint| (hint.id, started.duration_since(hint.submitted))),
                    );
                    result
                        .map(TaskOutput::Due)
                        .map_err(|error| attempt.store(Origin::Discovery, error))
                }));
            self.kinds.insert(task.id(), metadata);
            self.polling = true;
        }
    }

    fn fill_slots(&mut self) {
        while self.has_execution_slot() {
            let (id, retry) = if let Some((id, retry)) = self.claim_retries.take_due() {
                (id, Some(retry))
            } else {
                let Some(id) = self.queued.pop_front() else {
                    break;
                };
                if self.claim_retries.pending(&id) {
                    continue;
                }
                (id, None)
            };
            if !self.in_flight.insert(id.clone()) {
                continue;
            }
            let worker = Arc::clone(&self.worker);
            let priority = self.reconciliation.clone();
            let work_id = id.clone();
            let mut metadata = TaskMetadata::new(TaskKind::Agent(id));
            if let Some(retry) = retry {
                metadata.attempt = metadata
                    .attempt
                    .with_workspace_wait_revision(retry.revision);
            }
            let attempt = metadata.attempt.clone();
            let enqueued_at = self.enqueued_at;
            let discovery_id = self.queued_discovery_id;
            let task = self.tasks.spawn(async move {
                if let Some(retry) = retry {
                    diagnostics::claim_retry_started(&attempt, retry);
                } else {
                    diagnostics::slot_started(&attempt, enqueued_at.elapsed(), discovery_id);
                }
                let _priority = priority.foreground();
                // The query and local queue confer no authority; claim using fresh time.
                worker
                    .run_one(&work_id, SystemTime::now(), &attempt)
                    .await
                    .map(TaskOutput::Agent)
            });
            self.kinds.insert(task.id(), metadata);
        }
    }
}

#[cfg(test)]
#[path = "agent_scheduler_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "agent_scheduler_diagnostics_tests.rs"]
mod diagnostic_tests;
#[cfg(test)]
pub(super) use diagnostic_tests::Output as DiagnosticOutput;

#[cfg(test)]
#[path = "agent_scheduler_claim_retry_tests.rs"]
mod claim_retry_tests;
