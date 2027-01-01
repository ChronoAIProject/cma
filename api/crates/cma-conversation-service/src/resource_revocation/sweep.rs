use super::sweep_rules::{
    sweep_accept_page, sweep_claim, sweep_discovery_mask, sweep_discovery_output, sweep_drain, sweep_guard,
    sweep_reconciliation_output, sweep_scan, sweep_slot, ChildOutput, DrainPlan,
    ReconciliationGuard, ScanPlan, SweepPhase,
};
use super::{PendingPage, Progress, RevocationWorker};
use futures_util::future::BoxFuture;
use layer2_core::resource_access::execution::resource_execution_wire as wire;
use layer2_core::resource_access::execution::{ExecutionError, ExecutionResult};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;
use std::{future::Future, sync::Arc};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::task::{Id, JoinError, JoinSet};
use tokio::time::Instant;

mod supervision;

const OPERATION_CONCURRENCY: usize = 4;
const SCAN_INTERVAL: Duration = Duration::from_millis(250);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(3);

/// The host supplies its original discovery timeout, watchdog and activity state.
pub trait SweepHost: Sized + Send + Sync + 'static {
    type Activity: Clone + Send + Sync + 'static;
    type Reconciliation: Send + 'static;

    fn discover(
        activity: Option<Self::Activity>,
        read: impl Future<Output = ExecutionResult<PendingPage>> + Send,
        timeout: ExecutionError,
    ) -> impl Future<Output = ExecutionResult<PendingPage>> + Send;

    fn reconciliation(activity: &Self::Activity) -> Self::Reconciliation;

    fn waiting(activity: &Self::Activity, interval: Duration, reason: &'static str);

    fn scheduled(activity: &Self::Activity);

    fn supervise<Run, Drain>(
        owned: RevocationSweep<Self>,
        activity: Self::Activity,
        shutdown: watch::Receiver<bool>,
        run: Run,
        drain: Drain,
    ) -> JoinHandle<()>
    where
        Run: for<'a> FnMut(
                &'a mut RevocationSweep<Self>,
                Self::Activity,
                watch::Receiver<bool>,
            ) -> BoxFuture<'a, ()>
            + Send
            + 'static,
        Drain: for<'a> FnOnce(&'a mut RevocationSweep<Self>) -> BoxFuture<'a, ()> + Send + 'static;
}

#[async_trait::async_trait]
pub trait SweepWork: Send + Sync {
    async fn discover(&self, after: Option<&wire::Digest>) -> ExecutionResult<PendingPage>;
    async fn reconcile(&self, operation: &wire::Digest) -> ExecutionResult<Progress>;
}

#[async_trait::async_trait]
impl SweepWork for RevocationWorker {
    // formal: no decision — Forward the original scan cursor to the retained worker.
    async fn discover(&self, after: Option<&wire::Digest>) -> ExecutionResult<PendingPage> {
        self.discover(after).await
    }
    // formal: no decision — Forward the exact selected operation to the retained worker.
    async fn reconcile(&self, operation: &wire::Digest) -> ExecutionResult<Progress> {
        self.reconcile(operation).await
    }
}

pub enum SweepEvent {
    Discovered {
        count: usize,
        end_of_scan: bool,
    },
    DiscoveryFailed(ExecutionError),
    Reconciled {
        operation: wire::Digest,
        result: ExecutionResult<Progress>,
    },
    Waiting,
    SchedulingStopped,
}

enum TaskKind {
    Discovery,
    Reconciliation(wire::Digest),
}

type TaskOutput = ChildOutput<ExecutionResult<PendingPage>, ExecutionResult<Progress>>;

/// Own this driver outside the supervisor's cancellable scheduling future.
/// Construction starts no tasks; Mongo retains every operation's authority.
pub struct RevocationSweep<Host: SweepHost> {
    activity: Option<Host::Activity>,
    reconciliation: Option<Host::Reconciliation>,
    telemetry: Option<cma_kit_telemetry::worker::Worker>,
    work: Arc<dyn SweepWork>,
    tasks: JoinSet<TaskOutput>,
    kinds: HashMap<Id, TaskKind>,
    queued: VecDeque<wire::Digest>,
    in_flight: HashSet<wire::Digest>,
    cursor: Option<wire::Digest>,
    discovering: bool,
    next_scan: Instant,
    phase: SweepPhase<Instant>,
    drained: Vec<(wire::Digest, ExecutionResult<Progress>)>,
}

impl<Host: SweepHost> RevocationSweep<Host> {
    // formal: no decision — Forward the supplied worker to the original task driver.
    pub fn new(worker: Arc<RevocationWorker>) -> Self {
        Self::with_work(worker)
    }

    // formal: no decision — Initialize the driver, and schedule no child during construction.
    pub fn with_work(work: Arc<dyn SweepWork>) -> Self {
        Self {
            activity: None,
            reconciliation: None,
            telemetry: None,
            work,
            tasks: JoinSet::new(),
            kinds: HashMap::new(),
            queued: VecDeque::new(),
            in_flight: HashSet::new(),
            cursor: None,
            discovering: false,
            next_scan: Instant::now(),
            phase: SweepPhase::Open,
            drained: Vec::new(),
        }
    }

    /// Dropping this wait preserves children, their identities and scan state.
    // formal: core — Keep the original open phase and use the checked scan plan before awaiting a child. | super::sweep_rules::sweep_scan
    pub async fn next(&mut self) -> SweepEvent {
        if !sweep_accept_page(&self.phase) {
            return SweepEvent::SchedulingStopped;
        }
        self.fill_slots();
        let now = Instant::now();
        let scan = sweep_scan(
            self.discovering,
            self.queued.len(),
            self.in_flight.len(),
            OPERATION_CONCURRENCY,
            now.cmp(&self.next_scan),
        );
        if scan == ScanPlan::Start {
            let work = self.work.clone();
            let cursor = self.cursor.clone();
            let activity = self.activity.clone();
            let task = self.tasks.spawn(async move {
                TaskOutput::Discovery(
                    Host::discover(
                        activity,
                        work.discover(cursor.as_ref()),
                        ExecutionError::Unavailable,
                    )
                    .await,
                )
            });
            self.kinds.insert(task.id(), TaskKind::Discovery);
            self.discovering = true;
            self.next_scan = now + SCAN_INTERVAL;
        }
        let mut wake = now + SCAN_INTERVAL;
        if scan == ScanPlan::WakeAtScan {
            wake = wake.min(self.next_scan);
        }
        tokio::select! {
            biased;
            result = self.tasks.join_next_with_id(), if !self.tasks.is_empty() => {
                self.completed(result.expect("owned task exists"))
            }
            _ = tokio::time::sleep_until(wake) => SweepEvent::Waiting,
        }
    }

    // formal: core — Read capacity before popping the queue, then spawn only the exact newly claimed operation. | super::sweep_rules::sweep_claim
    fn fill_slots(&mut self) {
        loop {
            let active = self.in_flight.len();
            if !sweep_slot(active, OPERATION_CONCURRENCY) {
                break;
            }
            let Some(operation) = self.queued.pop_front() else {
                break;
            };
            let inserted = self.in_flight.insert(operation.clone());
            let Some(operation) = sweep_claim(active, OPERATION_CONCURRENCY, operation, inserted) else {
                continue;
            };
            let work = self.work.clone();
            let original = operation.clone();
            let task = self
                .tasks
                .spawn(async move { TaskOutput::Reconciliation(work.reconcile(&original).await) });
            self.kinds
                .insert(task.id(), TaskKind::Reconciliation(operation));
        }
        if sweep_guard(self.in_flight.len(), self.reconciliation.is_some())
            == ReconciliationGuard::Acquire
        {
            self.reconciliation = self.activity.as_ref().map(Host::reconciliation);
        }
        self.observe_queue();
    }

    // formal: no decision — Record the existing queue and child counts when telemetry is present.
    fn observe_queue(&self) {
        if let Some(telemetry) = &self.telemetry {
            telemetry.queue(self.queued.len(), self.in_flight.len());
        }
    }

    // formal: core — Keep task identity and original discovery order, excluding all active operations. | super::sweep_rules::sweep_discovery_mask, super::sweep_rules::sweep_reconciliation_output
    fn completed(&mut self, result: Result<(Id, TaskOutput), JoinError>) -> SweepEvent {
        let (id, output) = match result {
            Ok((id, output)) => (id, Some(output)),
            Err(error) => (error.id(), None),
        };
        let event = match self
            .kinds
            .remove(&id)
            .expect("every child retains its identity")
        {
            TaskKind::Discovery => {
                self.discovering = false;
                match sweep_discovery_output(output, ExecutionError::Unknown) {
                    Ok(page) => {
                        let count = page.operations.len();
                        let end_of_scan = page.next.is_none();
                        if sweep_accept_page(&self.phase) {
                            self.cursor = page.next;
                            let active = self.in_flight.iter().map(wire::Digest::as_str).collect::<Vec<_>>();
                            let observed = page.operations.iter().map(wire::Digest::as_str).collect::<Vec<_>>();
                            let selected = sweep_discovery_mask(&observed, &active);
                            self.queued = page
                                .operations
                                .into_iter()
                                .zip(selected)
                                .filter_map(|(id, keep)| keep.then_some(id))
                                .collect();
                        }
                        SweepEvent::Discovered { count, end_of_scan }
                    }
                    Err(error) => SweepEvent::DiscoveryFailed(error),
                }
            }
            TaskKind::Reconciliation(operation) => {
                self.in_flight.remove(&operation);
                if sweep_guard(self.in_flight.len(), self.reconciliation.is_some())
                    == ReconciliationGuard::Release
                {
                    self.reconciliation = None;
                }
                let result = sweep_reconciliation_output(output, ExecutionError::Unknown);
                SweepEvent::Reconciled { operation, result }
            }
        };
        self.observe_queue();
        event
    }

    /// Stop local admission, drain owned work, then report aborted IDs as Unknown.
    /// The first deadline and collected results survive cancellation of this wait.
    // formal: core — Start the drain once and use the same retained deadline and task set after a dropped wait. | super::sweep_rules::sweep_drain
    pub async fn shutdown(&mut self) -> Vec<(wire::Digest, ExecutionResult<Progress>)> {
        if sweep_drain(self.phase) == DrainPlan::Begin {
            self.phase = SweepPhase::Draining(Instant::now() + DRAIN_TIMEOUT);
            self.queued.clear();
            self.observe_queue();
        }
        while !self.tasks.is_empty() {
            let result = match sweep_drain(self.phase) {
                DrainPlan::JoinAborted => self.tasks.join_next_with_id().await,
                DrainPlan::WaitBeforeDeadline(deadline) => tokio::select! {
                    biased;
                    result = self.tasks.join_next_with_id() => result,
                    _ = tokio::time::sleep_until(deadline) => {
                        self.tasks.abort_all();
                        self.phase = SweepPhase::Aborted;
                        continue;
                    }
                },
                DrainPlan::Begin | DrainPlan::AlreadyClosed => unreachable!("running children keep a drain phase"),
            };
            if let SweepEvent::Reconciled { operation, result } =
                self.completed(result.expect("owned task exists"))
            {
                self.drained.push((operation, result));
            }
        }
        self.phase = SweepPhase::Closed;
        std::mem::take(&mut self.drained)
    }
}
