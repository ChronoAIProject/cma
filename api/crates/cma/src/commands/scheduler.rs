use crate::store::MongoSandboxStore;
use cma_conversation_service::scheduler_pickup::PickupOwnerScope;
use cma_conversation_service::{scheduler_pickup, ReconcileSchedule, MAX_DEFERRED};
use layer2_core::agent_ownership::OwnershipCoordinator;
use layer2_core::diagnostic_context::DiagnosticContext;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{
    AgentCommandWorker, CommandLedgerError, InterruptPickup, ScheduledAgentCommand,
};
use layer2_core::sandbox::store::{Page, PageRequest};
use layer2_core::AgentId;
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::{Id, JoinError, JoinHandle, JoinSet};
use tokio::time::{Instant, MissedTickBehavior};

const PAGE_SIZE: u16 = 50;
// Each discovery lane has at most one outstanding read on the shared tick.
const POLL_INTERVAL: Duration = Duration::from_millis(250);
const CANCEL_WAKE_SPACING: Duration = Duration::from_millis(50);

struct ControlPickup {
    store: Arc<MongoSandboxStore>,
    ownership: Option<Arc<OwnershipCoordinator>>,
    cursor: Option<(String, String)>,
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
        self.pickup = Some(ControlPickup {
            store,
            ownership,
            cursor: None,
        });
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
        let interval = self.interval;
        let drain_timeout = self.drain_timeout;
        let admitted = self.admitted;
        let cancel_wake = self.cancel_wake;
        let turn_terminal = self.turn_terminal;
        let mut work = ScheduledWork::new(self.worker, self.concurrency, self.reconcile_pacing);
        work.pickup = self.pickup;
        crate::worker_supervision::spawn(
            work,
            activity,
            shutdown,
            move |work, activity, mut shutdown| {
                let admitted = admitted.clone();
                let cancel_wake = cancel_wake.clone();
                let mut turn_terminal = turn_terminal.as_ref().map(broadcast::Sender::subscribe);
                Box::pin(async move {
                    work.activity = Some(activity.clone());
                    let telemetry = crate::telemetry::worker::Worker::start("agent_commands");
                    let mut ticker = tokio::time::interval(interval);
                    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
                    let mut idle_discovery = crate::worker_supervision::idle_discovery_ticker();
                    let mut admission_pending = false;
                    let control_wake = cancel_wake.as_ref().filter(|_| work.pickup.is_some());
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
                        let next_cancel_scan = work.next_cancel_scan;
                        tokio::select! {
                            changed = shutdown.changed() => {
                                if changed.is_err() || *shutdown.borrow() { break }
                            }
                            result = work.tasks.join_next_with_id(), if !work.tasks.is_empty() => {
                                if let Some(result) = result { work.completed(result); }
                            }
                            _ = ticker.tick() => {
                                let ordinary_due = admitted.is_none() || !work.discovery_empty;
                                work.tick(ordinary_due).await;
                            }
                            _ = idle_discovery.tick(), if admitted.is_some() && work.discovery_empty && work.can_wake() => work.poll(),
                            agent = async {
                                if let Some(wake) = &mut turn_terminal {
                                    wake.recv().await.ok()
                                } else {
                                    std::future::pending().await
                                }
                            } => {
                                if let Some(agent) = agent {
                                    work.turn_terminal(&agent);
                                    // A local completion only unblocks ordinary work.
                                    admission_pending |= admitted.is_some();
                                }
                            }
                            _ = async {
                                tokio::time::sleep_until(next_cancel_scan).await;
                                notified(&cancel_wake).await;
                            }, if cancel_wake.is_some() && work.can_wake_control() => {
                                if !*shutdown.borrow() {
                                    if !work.poll_controls().await {
                                        work.poll();
                                    }
                                    work.next_cancel_scan = Instant::now() + CANCEL_WAKE_SPACING;
                                }
                            }
                            _ = notified(&admitted), if admitted.is_some() && (work.can_wake() || control_wake.is_some()) => {
                                // A peer commit can include an Interrupt. Even an idle
                                // worker's next ordinary scan can stall on other Agents.
                                admission_pending = true;
                                if let Some(wake) = control_wake {
                                    wake.notify_one();
                                }
                            }
                        }
                        if !*shutdown.borrow() {
                            work.fill_slots();
                            if admission_pending && work.can_wake() {
                                admission_pending = false;
                                work.poll();
                            }
                        }
                        activity.scheduled();
                    }
                })
            },
            move |work| {
                Box::pin(async move {
                    if tokio::time::timeout(drain_timeout, async {
                        while let Some(result) = work.tasks.join_next_with_id().await {
                            work.completed(result);
                        }
                    })
                    .await
                    .is_err()
                    {
                        tracing::warn!(
                            pending = work.tasks.len(),
                            "Agent command scheduler drain timed out"
                        );
                        work.tasks.shutdown().await;
                    }
                })
            },
        )
    }
}

async fn notified(wake: &Option<Arc<Notify>>) {
    match wake {
        Some(wake) => wake.notified().await,
        None => std::future::pending().await,
    }
}

enum TaskKind {
    Discover,
    ControlPickup,
    Command(ScheduledAgentCommand, bool),
}
enum TaskOutput {
    Controls(Vec<ScheduledAgentCommand>, Option<(String, String)>),
    Discovered(Page<ScheduledAgentCommand>, bool),
    Completed(Duration),
}
type TaskResult = Result<TaskOutput, CommandLedgerError>;

struct ScheduledWork {
    pickup: Option<ControlPickup>,
    activity: Option<crate::worker_supervision::Activity>,
    worker: Arc<dyn CommandScheduleWork>,
    concurrency: usize,
    tasks: JoinSet<TaskResult>,
    kinds: HashMap<Id, TaskKind>,
    in_flight: BTreeSet<AgentCommandId>,
    not_before: HashMap<AgentCommandId, (Instant, Option<AgentId>)>,
    queued: VecDeque<ScheduledAgentCommand>,
    reconciliation: ReconcileSchedule,
    polling: bool,
    discovery_empty: bool,
    cursor: Option<String>,
    interrupt_cursor: Option<String>,
    next_cancel_scan: Instant,
}

impl ScheduledWork {
    fn new(
        worker: Arc<dyn CommandScheduleWork>,
        concurrency: usize,
        reconcile_pacing: bool,
    ) -> Self {
        Self {
            activity: None,
            pickup: None,
            worker,
            concurrency,
            tasks: JoinSet::new(),
            kinds: HashMap::new(),
            in_flight: BTreeSet::new(),
            not_before: HashMap::new(),
            queued: VecDeque::new(),
            reconciliation: ReconcileSchedule::new(reconcile_pacing),
            polling: false,
            discovery_empty: false,
            cursor: None,
            interrupt_cursor: None,
            next_cancel_scan: Instant::now(),
        }
    }

    fn can_poll(&self) -> bool {
        !self.polling
            && self.in_flight.len() < self.concurrency
            && !self.queued.iter().any(|item| item.interrupt)
    }

    fn can_wake(&self) -> bool {
        self.can_poll() && (self.pickup.is_none() || self.queued.is_empty())
    }

    fn can_wake_control(&self) -> bool {
        if self.pickup.is_none() {
            return self.can_wake();
        }
        self.can_poll_controls()
    }

    fn can_poll_controls(&self) -> bool {
        scheduler_pickup::can_poll_controls(self.has_control_capacity(), &self.queued, || {
            self.kinds
                .values()
                .any(|kind| matches!(kind, TaskKind::ControlPickup))
        })
    }

    // A committed interrupt must still be discoverable while a stale ordinary page is pending
    // or after its post-commit wake was lost. Both reads feed the same bounded execution queue.
    async fn poll_controls(&mut self) -> bool {
        let Some(pickup) = &self.pickup else {
            return false;
        };
        if !self.can_poll_controls() {
            return true;
        }
        let store = pickup.store.clone();
        let owners = match scheduler_pickup::pickup_owners(pickup.ownership.as_deref()).await {
            PickupOwnerScope::Unscoped => None,
            PickupOwnerScope::Current(ids) => Some(ids),
            PickupOwnerScope::Unavailable => return false,
        };
        let cursor = pickup.cursor.clone();
        let task = self.tasks.spawn(async move {
            let (items, next) = crate::worker_supervision::discover(
                None,
                store.pending_interrupts(owners, cursor, PAGE_SIZE),
                CommandLedgerError::Unavailable,
            )
            .await?;
            Ok(TaskOutput::Controls(items, next))
        });
        self.kinds.insert(task.id(), TaskKind::ControlPickup);
        true
    }

    fn enqueue(&mut self, items: Vec<ScheduledAgentCommand>) {
        scheduler_pickup::enqueue(
            &mut self.queued,
            items,
            &self.in_flight,
            &self.not_before,
            &self.reconciliation,
            || crate::telemetry::command_reconcile::Outcome::SkippedCurrent.record(),
        );
    }

    fn active_interrupts(&self) -> usize {
        self.kinds
            .values()
            .filter(|kind| matches!(kind, TaskKind::Command(item, _) if item.interrupt))
            .count()
    }

    // A late burst must get the same share as controls discovered with an
    // ordinary page. Existing attempts cannot be cancelled to reclaim slots.
    fn has_control_capacity(&self) -> bool {
        let active = self.in_flight.len();
        scheduler_pickup::control_capacity(active, self.concurrency, None)
            || scheduler_pickup::control_capacity(
                active,
                self.concurrency,
                Some(self.active_interrupts()),
            )
    }

    async fn tick(&mut self, ordinary_due: bool) {
        let backlog = !self.queued.is_empty();
        if (self.polling
            || self.discovery_empty
            || backlog
            || self.cursor.is_some()
            || self.in_flight.len() >= self.concurrency)
            && self.poll_controls().await
            && backlog
        {
            return;
        }
        if ordinary_due {
            self.poll();
        }
    }

    fn poll(&mut self) {
        let now = Instant::now();
        self.not_before.retain(|_, (deadline, _)| *deadline > now);
        self.reconciliation.prune(now);
        if !self.can_poll() {
            return;
        }
        let worker = self.worker.clone();
        // Ordinary work can fill its slots before the next page is reached.
        // Look ahead for interrupts without consuming the ordinary cursor.
        let interrupts_only = !self.queued.is_empty();
        let page = PageRequest {
            limit: PAGE_SIZE,
            cursor: if interrupts_only {
                self.interrupt_cursor.clone()
            } else {
                self.cursor.clone()
            },
        };
        let activity = self.activity.clone();
        let task = self.tasks.spawn(async move {
            crate::worker_supervision::discover(
                activity,
                worker.discover(&page, interrupts_only),
                CommandLedgerError::Unavailable,
            )
            .await
            .map(|page| TaskOutput::Discovered(page, interrupts_only))
        });
        self.kinds.insert(task.id(), TaskKind::Discover);
        self.polling = true;
        self.discovery_empty = false;
    }

    fn turn_terminal(&mut self, agent: &AgentId) {
        self.not_before
            .retain(|_, (_, waiting_agent)| waiting_agent.as_ref() != Some(agent));
        for kind in self.kinds.values_mut() {
            if let TaskKind::Command(item, woken) = kind {
                if item.turn_wait_agent.as_ref() == Some(agent) {
                    *woken = true;
                }
            }
        }
    }

    fn fill_slots(&mut self) {
        while !self.queued.is_empty() && self.has_control_capacity() {
            // Share available slots between backlogged classes, FIFO within
            // each class. Keep the last slot for a late first interrupt.
            let active = self.in_flight.len();
            let interrupts = self.active_interrupts();
            let prefer_interrupt = interrupts * 2 <= active;
            let reserved =
                self.concurrency > 2 && active + 1 == self.concurrency && interrupts == 0;
            let next = if active >= self.concurrency {
                self.queued.iter().position(|item| item.interrupt)
            } else if !reserved && self.queued.len() <= self.concurrency - active {
                Some(0)
            } else {
                self.queued
                    .iter()
                    .position(|item| item.interrupt == prefer_interrupt)
                    .or_else(|| (!reserved).then_some(0))
            };
            let Some(mut item) = next.and_then(|index| self.queued.remove(index)) else {
                break;
            };
            let id = &item.id;
            if self
                .not_before
                .get(id)
                .is_some_and(|(deadline, _)| *deadline > Instant::now())
                || !self.in_flight.insert(id.clone())
            {
                continue;
            }
            let worker = self.worker.clone();
            let work_id = id.clone();
            let dispatched = item.dispatched;
            let pending = item.pending_interrupt.take();
            let task = self.tasks.spawn(async move {
                let work = worker.run_one(&work_id, pending);
                let result = if dispatched {
                    crate::telemetry::command_reconcile::observe_dispatched(&work_id, work).await
                } else {
                    work.await
                };
                result.map(TaskOutput::Completed)
            });
            self.kinds.insert(task.id(), TaskKind::Command(item, false));
        }
    }

    fn completed(&mut self, result: Result<(Id, TaskResult), JoinError>) {
        let id = match &result {
            Ok((id, _)) => *id,
            Err(error) => error.id(),
        };
        let phase = if matches!(
            self.kinds.get(&id),
            Some(TaskKind::Discover | TaskKind::ControlPickup)
        ) {
            "discovery"
        } else {
            "execution"
        };
        let outcome = match &result {
            Ok((_, Ok(_))) => "ok",
            Ok((_, Err(_))) => "error",
            Err(_) => "terminated",
        };
        crate::telemetry::worker::completed("agent_commands", phase, outcome);
        match self.kinds.remove(&id) {
            Some(TaskKind::Discover) => self.polling = false,
            Some(TaskKind::Command(item, woken)) => {
                let id = item.id;
                self.in_flight.remove(&id);
                let now = Instant::now();
                let delay = match &result {
                    Ok((_, Ok(TaskOutput::Completed(delay)))) => {
                        if item.dispatched {
                            self.reconciliation.succeeded(&id, now);
                        }
                        *delay
                    }
                    _ if item.dispatched => {
                        crate::telemetry::command_reconcile::Outcome::Error.record();
                        if result.is_err() {
                            crate::telemetry::command_reconcile::retry_warning(
                                &id,
                                "task_terminated",
                                None,
                            );
                        }
                        self.reconciliation.failed(&id, now)
                    }
                    _ => Duration::ZERO,
                };
                if !woken && !delay.is_zero() && self.not_before.len() < MAX_DEFERRED {
                    // Backoff belongs to discovery, not a scarce execution slot.
                    self.not_before
                        .insert(id, (now + delay, item.turn_wait_agent));
                }
            }
            Some(TaskKind::ControlPickup) | None => {}
        }
        match result {
            Ok((_, Ok(TaskOutput::Discovered(page, interrupts_only)))) => {
                self.interrupt_cursor = page.next.clone();
                // Advance even when all rows remain blocked. Return to the
                // beginning only at the end of a successful scan; IO errors
                // retain the cursor for retry without starving later pages.
                if !interrupts_only {
                    self.discovery_empty =
                        self.cursor.is_none() && page.next.is_none() && page.items.is_empty();
                    self.cursor = page.next;
                }
                self.enqueue(page.items);
            }
            Ok((_, Ok(TaskOutput::Controls(items, next)))) => {
                if let Some(pickup) = &mut self.pickup {
                    pickup.cursor = next;
                }
                self.enqueue(items);
            }
            Ok((_, Ok(TaskOutput::Completed(_)))) => {}
            Ok((_, Err(CommandLedgerError::StaleClaim | CommandLedgerError::Conflict))) => {}
            Ok((_, Err(error))) => {
                tracing::error!(
                    target: "cma::bridge::operations",
                    operation = "command_worker_failure", code = error.code(),
                    "Agent command work failed"
                )
            }
            Err(error) => {
                tracing::error!(
                    cancelled = error.is_cancelled(),
                    panicked = error.is_panic(),
                    "Agent command task terminated unexpectedly"
                )
            }
        }
    }
}

#[cfg(test)]
#[path = "scheduler_tests.rs"]
mod tests;
