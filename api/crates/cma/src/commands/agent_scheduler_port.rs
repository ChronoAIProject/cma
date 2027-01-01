use crate::store::MongoSandboxStore;
use cma_conversation_service::agent_command_scheduler::{
    AgentScheduleHost, AgentScheduleSignals, AgentSchedulerWork,
};
#[cfg(test)]
use cma_conversation_service::agent_command_scheduler::{TaskOutput, PAGE_SIZE};
use layer2_core::agent_ownership::OwnershipCoordinator;
use layer2_core::diagnostic_context::DiagnosticContext;
use std::sync::Arc;
use std::time::Duration;

use cma_conversation_service::agent_command_worker::{
    AgentCommandWorker, InterruptPickup, ScheduledAgentCommand,
};
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::CommandLedgerError;
use layer2_core::sandbox::store::{Page, PageRequest};
use layer2_core::AgentId;
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::JoinHandle;

// Each discovery lane has at most one outstanding read on the shared tick.
const POLL_INTERVAL: Duration = Duration::from_millis(250);

struct ControlPickup {
    store: Arc<MongoSandboxStore>,
    ownership: Option<Arc<OwnershipCoordinator>>,
}

pub(crate) struct CommandScheduler {
    worker: Arc<dyn CommandScheduleWork>,
    pickup: Option<ControlPickup>,
    interval: Duration,
    concurrency: usize,
    drain_timeout: Duration,
    reconcile_pacing: bool,
    admitted: Option<Arc<Notify>>,
    cancel_wake: Option<Arc<Notify>>,
    turn_terminal: Option<broadcast::Sender<AgentId>>,
}

#[async_trait::async_trait]
trait CommandScheduleWork: Send + Sync {
    async fn discover(
        &self,
        page: &PageRequest,
        interrupts_only: bool,
    ) -> Result<Page<ScheduledAgentCommand>, CommandLedgerError>;
    async fn run_one(
        &self,
        id: &AgentCommandId,
        pending: Option<Box<InterruptPickup>>,
    ) -> Result<Duration, CommandLedgerError>;
}

#[async_trait::async_trait]
impl CommandScheduleWork for AgentCommandWorker {
    async fn discover(
        &self,
        page: &PageRequest,
        interrupts_only: bool,
    ) -> Result<Page<ScheduledAgentCommand>, CommandLedgerError> {
        let discovery = DiagnosticContext::background("command_scheduler")
            .with_phase("discovery")
            .scope(self.discover_scheduled_page(page, interrupts_only))
            .await?;
        if discovery.heads_failed {
            crate::telemetry::command_reconcile::heads_failed();
        }
        Ok(discovery.page)
    }

    async fn run_one(
        &self,
        id: &AgentCommandId,
        pending: Option<Box<InterruptPickup>>,
    ) -> Result<Duration, CommandLedgerError> {
        DiagnosticContext::background("command_scheduler")
            .with_phase("execution")
            .scope(self.run_with_pickup(id, pending))
            .await
    }
}

impl CommandScheduler {
    pub(crate) fn new(worker: Arc<AgentCommandWorker>) -> Self {
        Self {
            worker,
            pickup: None,
            interval: POLL_INTERVAL,
            concurrency: 8,
            drain_timeout: Duration::from_secs(3),
            reconcile_pacing: false,
            admitted: None,
            cancel_wake: None,
            turn_terminal: None,
        }
    }

    pub(crate) fn with_reconcile_pacing(mut self, enabled: bool) -> Self {
        self.reconcile_pacing = enabled;
        self
    }

    pub(crate) fn with_control_pickup(
        mut self,
        store: Arc<MongoSandboxStore>,
        ownership: Option<Arc<OwnershipCoordinator>>,
    ) -> Self {
        self.pickup = Some(ControlPickup { store, ownership });
        self
    }

    pub(crate) fn with_cancel_wake(mut self, wake: Option<Arc<Notify>>) -> Self {
        self.cancel_wake = wake;
        self
    }

    pub(crate) fn with_idle_discovery_pacing(mut self, admitted: Option<Arc<Notify>>) -> Self {
        self.admitted = admitted;
        self
    }

    pub(crate) fn with_turn_terminal_wake(mut self, wake: broadcast::Sender<AgentId>) -> Self {
        self.turn_terminal = Some(wake);
        self
    }

    #[cfg(test)]
    pub(crate) fn spawn(self, shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        self.spawn_supervised(
            shutdown,
            crate::worker_supervision::Workers::new().get("agent_commands"),
        )
    }

    pub(crate) fn spawn_supervised(
        self,
        shutdown: watch::Receiver<bool>,
        activity: crate::worker_supervision::Activity,
    ) -> JoinHandle<()> {
        let Self {
            worker,
            pickup,
            interval,
            concurrency,
            drain_timeout,
            reconcile_pacing,
            admitted,
            cancel_wake,
            turn_terminal,
        } = self;
        crate::worker_supervision::spawn(
            scheduled_work_with_pickup(worker, concurrency, reconcile_pacing, pickup),
            activity,
            shutdown,
            move |work, activity, shutdown| {
                let signals = AgentScheduleSignals {
                    interval,
                    admitted: admitted.clone(),
                    cancel_wake: cancel_wake.clone(),
                    turn_terminal: turn_terminal.as_ref().map(broadcast::Sender::subscribe),
                };
                Box::pin(work.run(activity, shutdown, signals))
            },
            move |work| Box::pin(work.drain(drain_timeout)),
        )
    }

    #[cfg(test)]
    fn into_work(self) -> ScheduledWork {
        scheduled_work_with_pickup(
            self.worker,
            self.concurrency,
            self.reconcile_pacing,
            self.pickup,
        )
    }
}

type ScheduledWork = AgentSchedulerWork<CmaSchedulerHost>;

#[cfg(test)]
fn scheduled_work(
    worker: Arc<dyn CommandScheduleWork>,
    concurrency: usize,
    reconcile_pacing: bool,
) -> ScheduledWork {
    scheduled_work_with_pickup(worker, concurrency, reconcile_pacing, None)
}

fn scheduled_work_with_pickup(
    worker: Arc<dyn CommandScheduleWork>,
    concurrency: usize,
    reconcile_pacing: bool,
    pickup: Option<ControlPickup>,
) -> ScheduledWork {
    let host = Arc::new(CmaSchedulerHost(worker));
    let mut work = AgentSchedulerWork::new(host, concurrency, reconcile_pacing);
    if let Some(pickup) = pickup {
        work.with_control_pickup(pickup.store, pickup.ownership);
    }
    work
}

struct CmaSchedulerHost(Arc<dyn CommandScheduleWork>);

impl AgentScheduleHost for CmaSchedulerHost {
    type Activity = crate::worker_supervision::Activity;
    type PickupStore = Arc<MongoSandboxStore>;
    type Telemetry = crate::telemetry::worker::Worker;

    async fn discover(
        &self,
        activity: Option<Self::Activity>,
        page: &PageRequest,
        interrupts_only: bool,
    ) -> Result<Page<ScheduledAgentCommand>, CommandLedgerError> {
        crate::worker_supervision::discover(
            activity,
            self.0.discover(page, interrupts_only),
            CommandLedgerError::Unavailable,
        )
        .await
    }

    async fn pending_interrupts(
        &self,
        store: Self::PickupStore,
        owners: Option<Vec<String>>,
        cursor: Option<(String, String)>,
        limit: u16,
    ) -> Result<(Vec<ScheduledAgentCommand>, Option<(String, String)>), CommandLedgerError> {
        crate::worker_supervision::discover(
            None,
            store.pending_interrupts(owners, cursor, limit),
            CommandLedgerError::Unavailable,
        )
        .await
    }

    async fn run_one(
        &self,
        id: &AgentCommandId,
        pending: Option<Box<InterruptPickup>>,
        dispatched: bool,
    ) -> Result<Duration, CommandLedgerError> {
        let work = self.0.run_one(id, pending);
        if dispatched {
            crate::telemetry::command_reconcile::observe_dispatched(id, work).await
        } else {
            work.await
        }
    }

    fn idle_discovery_ticker() -> tokio::time::Interval {
        crate::worker_supervision::idle_discovery_ticker()
    }

    fn start_telemetry() -> Self::Telemetry {
        crate::telemetry::worker::Worker::start("agent_commands")
    }

    fn observe_wait(
        activity: &Self::Activity,
        telemetry: &Self::Telemetry,
        interval: Duration,
        waiting: &'static str,
        queued: usize,
        in_flight: usize,
    ) {
        activity.waiting(interval, waiting);
        telemetry.heartbeat();
        telemetry.queue(queued, in_flight);
    }

    fn scheduled(activity: &Self::Activity) {
        activity.scheduled();
    }

    fn completed(phase: &'static str, outcome: &'static str) {
        crate::telemetry::worker::completed("agent_commands", phase, outcome);
    }

    fn skipped_current() {
        crate::telemetry::command_reconcile::Outcome::SkippedCurrent.record();
    }

    fn reconciliation_failed(id: &AgentCommandId, terminated: bool) {
        crate::telemetry::command_reconcile::Outcome::Error.record();
        if terminated {
            crate::telemetry::command_reconcile::retry_warning(id, "task_terminated", None);
        }
    }
}

#[cfg(test)]
#[path = "scheduler_tests.rs"]
mod tests;
