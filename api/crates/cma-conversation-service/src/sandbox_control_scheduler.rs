//! Schedule existing Sandbox control operations through their installed worker.

use crate::{
    sandbox_scheduler_rules::{
        sandbox_active_id, sandbox_discovery_allowed, sandbox_drain_expired,
        sandbox_schedule_change, sandbox_schedule_wait, sandbox_task_outcome, sandbox_task_release,
        SandboxTaskKind, SandboxTaskOutcome, SandboxTaskOutput, SandboxTaskRelease, SandboxWait,
    },
    scheduler_pickup::control_capacity,
};
use layer2_core::{
    ids::SandboxCommandId,
    sandbox::{
        control::SandboxControlError,
        store::{Page, PageRequest},
    },
};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    future::Future,
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::watch,
    task::{Id, JoinError, JoinSet},
    time::MissedTickBehavior,
};

pub const PAGE_SIZE: u16 = 50;

pub trait SandboxScheduleHost: Send + Sync + 'static {
    type Activity: Clone + Send + 'static;
    type Telemetry: Send;

    fn discover(
        &self,
        activity: Option<Self::Activity>,
        page: &PageRequest,
    ) -> impl Future<Output = Result<Page<SandboxCommandId>, SandboxControlError>> + Send;

    fn run_one(
        &self,
        id: &SandboxCommandId,
    ) -> impl Future<Output = Result<(), SandboxControlError>> + Send;

    fn start_telemetry() -> Self::Telemetry;

    fn observe_wait(
        activity: &Self::Activity,
        telemetry: &Self::Telemetry,
        interval: Duration,
        waiting: SandboxWait,
        queued: usize,
        in_flight: usize,
    );

    fn scheduled(activity: &Self::Activity);
    fn completed(phase: &'static str, outcome: &'static str);
}

type TaskKind = SandboxTaskKind<SandboxCommandId>;
type TaskOutput = SandboxTaskOutput<Page<SandboxCommandId>>;
type TaskResult = Result<TaskOutput, SandboxControlError>;

pub struct SandboxSchedulerWork<Host: SandboxScheduleHost> {
    activity: Option<Host::Activity>,
    host: Arc<Host>,
    concurrency: usize,
    tasks: JoinSet<TaskResult>,
    kinds: HashMap<Id, TaskKind>,
    in_flight: BTreeSet<SandboxCommandId>,
    queued: VecDeque<SandboxCommandId>,
    polling: bool,
    cursor: Option<String>,
}

impl<Host: SandboxScheduleHost> SandboxSchedulerWork<Host> {
    // formal: no decision — Retain the given worker and limit in the new scheduler state.
    pub fn new(host: Arc<Host>, concurrency: usize) -> Self {
        Self {
            activity: None,
            host,
            concurrency,
            tasks: JoinSet::new(),
            kinds: HashMap::new(),
            in_flight: BTreeSet::new(),
            queued: VecDeque::new(),
            polling: false,
            cursor: None,
        }
    }

    // formal: core — Apply the checked discovery gate before spawning the original cursor read. | sandbox_scheduler_rules::sandbox_discovery_allowed
    fn poll(&mut self) {
        if !sandbox_discovery_allowed(
            self.in_flight.len(),
            self.concurrency,
            self.queued.len(),
            self.polling,
        ) {
            return;
        }
        let host = self.host.clone();
        let page = PageRequest {
            limit: PAGE_SIZE,
            cursor: self.cursor.clone(),
        };
        let activity = self.activity.clone();
        let task = self.tasks.spawn(async move {
            host.discover(activity, &page)
                .await
                .map(TaskOutput::Discovered)
        });
        self.kinds.insert(task.id(), TaskKind::Discover);
        self.polling = true;
    }

    // formal: core — Apply ordinary capacity before consuming the head and inserting a distinct active command. | scheduler_pickup::control_capacity
    fn fill_slots(&mut self) {
        while control_capacity(self.in_flight.len(), self.concurrency, None) {
            let Some(id) = self.queued.pop_front() else {
                break;
            };
            if !self.in_flight.insert(id.clone()) {
                continue;
            }
            let host = self.host.clone();
            let work_id = id.clone();
            let task = self
                .tasks
                .spawn(async move { host.run_one(&work_id).await.map(|()| TaskOutput::Completed) });
            self.kinds.insert(task.id(), TaskKind::Command(id));
        }
    }

    // formal: core — Release the tracked task, then apply the exact result to the queue and cursor. | sandbox_scheduler_rules::sandbox_task_outcome
    fn completed(&mut self, result: Result<(Id, TaskResult), JoinError>) {
        let id = match &result {
            Ok((id, _)) => *id,
            Err(error) => error.id(),
        };
        let phase = if matches!(self.kinds.get(&id), Some(TaskKind::Discover)) {
            "discovery"
        } else {
            "execution"
        };
        let outcome = match &result {
            Ok((_, Ok(_))) => "ok",
            Ok((_, Err(_))) => "error",
            Err(_) => "terminated",
        };
        Host::completed(phase, outcome);
        match sandbox_task_release(self.kinds.remove(&id)) {
            SandboxTaskRelease::ClearDiscovery => self.polling = false,
            SandboxTaskRelease::RemoveCommand(id) => {
                self.in_flight.remove(&id);
            }
            SandboxTaskRelease::Unknown => {}
        }
        match sandbox_task_outcome(result.map(|(_, outcome)| outcome)) {
            SandboxTaskOutcome::ReplacePage(page) => {
                // Advance even when all rows remain blocked. Return to the
                // beginning only at the end of a successful scan; IO errors
                // retain the cursor for retry without starving later pages.
                self.cursor = page.next;
                self.queued = page
                    .items
                    .into_iter()
                    .filter(|id| {
                        let active = self.in_flight.get(id).map(SandboxCommandId::as_str);
                        !sandbox_active_id(id.as_str(), active)
                    })
                    .collect();
            }
            SandboxTaskOutcome::Finished
            | SandboxTaskOutcome::WorkerError(SandboxControlError::Conflict) => {}
            SandboxTaskOutcome::WorkerError(error) => {
                tracing::error!(target: "cma::commands::sandbox_scheduler", error = %error, "Sandbox command work failed")
            }
            SandboxTaskOutcome::Terminated(error) => {
                tracing::error!(target: "cma::commands::sandbox_scheduler", error = %error, "Sandbox command task terminated unexpectedly")
            }
        }
    }
    // formal: core — Report the checked wait state and preserve the original select and shutdown order. | sandbox_scheduler_rules::sandbox_schedule_change
    pub async fn run(
        &mut self,
        activity: Host::Activity,
        mut shutdown: watch::Receiver<bool>,
        interval: Duration,
    ) {
        self.activity = Some(activity.clone());
        let telemetry = Host::start_telemetry();
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            let in_flight = self.in_flight.len();
            Host::observe_wait(
                &activity,
                &telemetry,
                interval,
                sandbox_schedule_wait(in_flight, self.concurrency, self.polling),
                self.queued.len(),
                in_flight,
            );
            if *shutdown.borrow() {
                break;
            }
            tokio::select! {
                changed = shutdown.changed() => {
                    let current = changed.ok().map(|()| *shutdown.borrow());
                    if !sandbox_schedule_change(current) { break; }
                }
                result = self.tasks.join_next_with_id(), if !self.tasks.is_empty() => {
                    if let Some(result) = result { self.completed(result); }
                }
                _ = ticker.tick() => self.poll(),
            }
            if !*shutdown.borrow() {
                self.fill_slots();
            }
            Host::scheduled(&activity);
        }
    }

    // formal: core — Let the task set settle under the original timeout, then abort remaining work on elapsed. | sandbox_scheduler_rules::sandbox_drain_expired
    pub async fn drain(&mut self, timeout: Duration) {
        let observed = tokio::time::timeout(timeout, async {
            while let Some(result) = self.tasks.join_next_with_id().await {
                self.completed(result);
            }
        })
        .await;
        if sandbox_drain_expired(observed) {
            tracing::warn!(
                target: "cma::commands::sandbox_scheduler",
                pending = self.tasks.len(),
                "Sandbox command scheduler drain timed out"
            );
            self.tasks.shutdown().await;
        }
    }
}
