use crate::agent_schedule_rules::{
    agent_control_capacity_with, agent_dedicated_pickup, agent_discovery_advance,
    agent_discovery_cursor, agent_idle_tick_with, agent_normal_tick, agent_ordinary_after_probe,
    agent_ordinary_poll_with, agent_ordinary_wake, agent_probe_controls, agent_queue_index,
    agent_queue_lane, agent_reconciliation_delay, agent_remember_retry, agent_start_slot,
    agent_task_class_count, agent_terminal_wake, agent_wake_after_admission, AgentDiscovery,
    AgentDiscoveryAdvance, AgentExecutionRead, AgentQueueLane, AgentReconciliationDelay, AgentTaskClass,
};
use crate::sandbox_scheduler_rules::{
    sandbox_drain_expired, sandbox_schedule_change, sandbox_schedule_wait, SandboxWait,
};
use crate::scheduler_pickup::PickupOwnerScope;
use crate::{scheduler_pickup, ReconcileSchedule, MAX_DEFERRED};
use layer2_core::agent_ownership::OwnershipCoordinator;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{CommandLedgerError, InterruptPickup, ScheduledAgentCommand};
use layer2_core::sandbox::store::{Page, PageRequest};
use layer2_core::AgentId;
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::{Id, JoinError, JoinSet};
use tokio::time::{Instant, MissedTickBehavior};

pub const PAGE_SIZE: u16 = 50;
const CANCEL_WAKE_SPACING: Duration = Duration::from_millis(50);

struct ControlPickup<Pickup> {
    store: Pickup,
    ownership: Option<Arc<OwnershipCoordinator>>,
    cursor: Option<(String, String)>,
}

pub trait AgentScheduleHost: Send + Sync + 'static {
    type Activity: Clone + Send + 'static;
    type PickupStore: Clone + Send + Sync + 'static;
    type Telemetry: Send;

    fn discover(
        &self,
        activity: Option<Self::Activity>,
        page: &PageRequest,
        interrupts_only: bool,
    ) -> impl Future<Output = Result<Page<ScheduledAgentCommand>, CommandLedgerError>> + Send;

    fn pending_interrupts(
        &self,
        store: Self::PickupStore,
        owners: Option<Vec<String>>,
        cursor: Option<(String, String)>,
        limit: u16,
    ) -> impl Future<
        Output = Result<(Vec<ScheduledAgentCommand>, Option<(String, String)>), CommandLedgerError>,
    > + Send;

    fn run_one(
        &self,
        id: &AgentCommandId,
        pending: Option<Box<InterruptPickup>>,
        dispatched: bool,
    ) -> impl Future<Output = Result<Duration, CommandLedgerError>> + Send;

    fn idle_discovery_ticker() -> tokio::time::Interval;
    fn start_telemetry() -> Self::Telemetry;
    fn observe_wait(
        activity: &Self::Activity,
        telemetry: &Self::Telemetry,
        interval: Duration,
        waiting: &'static str,
        queued: usize,
        in_flight: usize,
    );
    fn scheduled(activity: &Self::Activity);
    fn completed(phase: &'static str, outcome: &'static str);
    fn skipped_current();
    fn reconciliation_failed(id: &AgentCommandId, terminated: bool);
}

pub struct AgentScheduleSignals {
    pub interval: Duration,
    pub admitted: Option<Arc<Notify>>,
    pub cancel_wake: Option<Arc<Notify>>,
    pub turn_terminal: Option<broadcast::Receiver<AgentId>>,
}

// formal: no decision — Forward the configured notification or wait indefinitely when absent.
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
pub enum TaskOutput {
    Controls(Vec<ScheduledAgentCommand>, Option<(String, String)>),
    Discovered(Page<ScheduledAgentCommand>, bool),
    Completed(Duration),
}
pub type TaskResult = Result<TaskOutput, CommandLedgerError>;

pub struct AgentSchedulerWork<Host: AgentScheduleHost> {
    pickup: Option<ControlPickup<Host::PickupStore>>,
    activity: Option<Host::Activity>,
    host: Arc<Host>,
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

impl<Host: AgentScheduleHost> AgentSchedulerWork<Host> {
    // formal: no decision — Retain the worker, concurrency and pacing and initialize queues.
    pub fn new(host: Arc<Host>, concurrency: usize, reconcile_pacing: bool) -> Self {
        Self {
            activity: None,
            pickup: None,
            host,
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

    // formal: core — Inspect queued interrupts after the checked capacity and pending-read guard. | agent_schedule_rules::agent_ordinary_poll_with
    fn can_poll(&self) -> bool {
        agent_ordinary_poll_with(self.in_flight.len(), self.concurrency, self.polling, || {
            scheduler_pickup::has_queued_interrupt(&self.queued)
        })
    }

    // formal: core — Pass ordinary readiness, dedicated pickup presence and queue length. | agent_schedule_rules::agent_ordinary_wake
    pub fn can_wake(&self) -> bool {
        agent_ordinary_wake(self.can_poll(), self.pickup.is_some(), self.queued.len())
    }

    // formal: core — Project the original pickup option and forward the selected eligibility. | agent_schedule_rules::agent_ordinary_wake
    fn can_wake_control(&self) -> bool {
        if self.pickup.is_none() {
            return self.can_wake();
        }
        self.can_poll_controls()
    }

    // formal: core — Check the original queue before the pending task registration and only after capacity. | agent_schedule_rules::agent_dedicated_pickup
    fn can_poll_controls(&self) -> bool {
        agent_dedicated_pickup(
            self.has_control_capacity(),
            || scheduler_pickup::has_queued_interrupt(&self.queued),
            || self.registered_task_count(AgentTaskClass::Pickup) != 0,
        )
    }

    // A committed interrupt must still be discoverable while a stale ordinary page is pending
    // or after its post-commit wake was lost. Both reads feed the same bounded execution queue.
    // formal: core — Require the checked dedicated pickup eligibility and exact owner scope before the Store read. | scheduler_pickup::pickup_owner_scope
    async fn poll_controls(&mut self) -> bool {
        let Some(pickup) = &self.pickup else {
            return false;
        };
        if !self.can_poll_controls() {
            return true;
        }
        let store = pickup.store.clone();
        let host = self.host.clone();
        let owners = match scheduler_pickup::pickup_owners(pickup.ownership.as_deref()).await {
            PickupOwnerScope::Unscoped => None,
            PickupOwnerScope::Current(ids) => Some(ids),
            PickupOwnerScope::Unavailable => return false,
        };
        let cursor = pickup.cursor.clone();
        let task = self.tasks.spawn(async move {
            let (items, next) = host
                .pending_interrupts(store, owners, cursor, PAGE_SIZE)
                .await?;
            Ok(TaskOutput::Controls(items, next))
        });
        self.kinds.insert(task.id(), TaskKind::ControlPickup);
        true
    }

    // formal: core — Pass the original queue, active set and backoff to the shared enqueue operation. | scheduler_pickup::queue_id_available
    pub fn enqueue(&mut self, items: Vec<ScheduledAgentCommand>) {
        scheduler_pickup::enqueue(
            &mut self.queued,
            items,
            &self.in_flight,
            &self.not_before,
            &self.reconciliation,
            Host::skipped_current,
        );
    }

    // formal: core — Count the original registered tasks by their exact pickup or interrupt class. | agent_schedule_rules::agent_task_class_count
    fn registered_task_count(&self, class: AgentTaskClass) -> usize {
        let tasks: Vec<_> = self.kinds.values().map(|kind| match kind {
            TaskKind::ControlPickup => AgentTaskClass::Pickup,
            TaskKind::Command(item, _) if item.interrupt => AgentTaskClass::Interrupt,
            TaskKind::Command(_, _) | TaskKind::Discover => AgentTaskClass::Other,
        }).collect();
        agent_task_class_count(&tasks, class)
    }

    // A late burst must get the same share as controls discovered with an
    // ordinary page. Existing attempts cannot be cancelled to reclaim slots.
    // formal: core — Use current active count and observe registered interrupts only after the ordinary limit. | agent_schedule_rules::agent_control_capacity_with
    fn has_control_capacity(&self) -> bool {
        let active = self.in_flight.len();
        agent_control_capacity_with(active, self.concurrency, || self.registered_task_count(AgentTaskClass::Interrupt))
    }

    // formal: core — Forward the checked control trigger to the Store read and the reached result to the ordinary polling rule. | agent_schedule_rules::agent_ordinary_after_probe
    pub async fn tick(&mut self, ordinary_due: bool) {
        let queued = self.queued.len();
        let probe_requested = agent_probe_controls(
            self.polling,
            self.discovery_empty,
            queued,
            self.cursor.is_some(),
            self.in_flight.len(),
            self.concurrency,
        );
        let probed = if probe_requested {
            Some(self.poll_controls().await)
        } else {
            None
        };
        if agent_ordinary_after_probe(ordinary_due, queued, probed) {
            self.poll();
        }
    }

    // formal: core — Carry the selected original cursor into discovery and register the exact resulting task. | agent_schedule_rules::agent_discovery_cursor
    pub fn poll(&mut self) {
        let now = Instant::now();
        self.not_before.retain(|_, (deadline, _)| *deadline > now);
        self.reconciliation.prune(now);
        if !self.can_poll() {
            return;
        }
        let host = self.host.clone();
        // Ordinary work can fill its slots before the next page is reached.
        // Look ahead for interrupts without consuming the ordinary cursor.
        let request = agent_discovery_cursor(
            self.queued.len(),
            self.cursor.as_deref(),
            self.interrupt_cursor.as_deref(),
        );
        let (cursor, interrupts_only) = match request {
            AgentDiscovery::Ordinary(cursor) => (cursor, false),
            AgentDiscovery::Interrupts(cursor) => (cursor, true),
        };
        let page = PageRequest {
            limit: PAGE_SIZE,
            cursor: cursor.map(str::to_owned),
        };
        let activity = self.activity.clone();
        let task = self.tasks.spawn(async move {
            host.discover(activity, &page, interrupts_only)
                .await
                .map(|page| TaskOutput::Discovered(page, interrupts_only))
        });
        self.kinds.insert(task.id(), TaskKind::Discover);
        self.polling = true;
        self.discovery_empty = false;
    }

    // formal: core — Remove backoff and mark only the checked waiting Agent match. | agent_schedule_rules::agent_terminal_wake
    fn turn_terminal(&mut self, agent: &AgentId) {
        self.not_before.retain(|_, (_, waiting_agent)| {
            !agent_terminal_wake(agent.as_str(), waiting_agent.as_ref().map(AgentId::as_str))
        });
        for kind in self.kinds.values_mut() {
            if let TaskKind::Command(item, woken) = kind {
                if agent_terminal_wake(
                    agent.as_str(),
                    item.turn_wait_agent.as_ref().map(AgentId::as_str),
                ) {
                    *woken = true;
                }
            }
        }
    }

    // formal: core — Select the checked FIFO position and use the original task set and admission maps. | agent_schedule_rules::agent_queue_index
    pub fn fill_slots(&mut self) {
        while !self.queued.is_empty() && self.has_control_capacity() {
            // Share available slots between backlogged classes, FIFO within
            // each class. Keep the last slot for a late first interrupt.
            let active = self.in_flight.len();
            let interrupts = self.registered_task_count(AgentTaskClass::Interrupt);
            let lane = agent_queue_lane(active, self.concurrency, interrupts, self.queued.len());
            let oldest = matches!(lane, AgentQueueLane::Oldest);
            let pending_classes = if oldest {
                Vec::new()
            } else {
                self.queued.iter().map(|item| item.interrupt).collect()
            };
            let next = agent_queue_index(lane, &pending_classes);
            let Some(mut item) = next.and_then(|index| self.queued.remove(index)) else {
                break;
            };
            let id = &item.id;
            let remaining_ns = self.not_before.get(id).and_then(|(deadline, _)| {
                deadline
                    .checked_duration_since(Instant::now())
                    .map(|remaining| remaining.as_nanos())
            });
            if !agent_start_slot(remaining_ns, || self.in_flight.insert(id.clone())) {
                continue;
            }
            let host = self.host.clone();
            let work_id = id.clone();
            let dispatched = item.dispatched;
            let pending = item.pending_interrupt.take();
            let task = self.tasks.spawn(async move {
                host.run_one(&work_id, pending, dispatched)
                    .await
                    .map(TaskOutput::Completed)
            });
            self.kinds.insert(task.id(), TaskKind::Command(item, false));
        }
    }

    // formal: core — Apply checked reconciliation and cursor decisions to the same task registration and result. | agent_schedule_rules::agent_reconciliation_delay
    pub fn completed(&mut self, result: Result<(Id, TaskResult), JoinError>) {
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
        Host::completed(phase, outcome);
        match self.kinds.remove(&id) {
            Some(TaskKind::Discover) => self.polling = false,
            Some(TaskKind::Command(item, woken)) => {
                let id = item.id;
                self.in_flight.remove(&id);
                let now = Instant::now();
                let observation = match &result {
                    Ok((_, Ok(TaskOutput::Completed(delay)))) => {
                        AgentExecutionRead::Completed(*delay)
                    }
                    Err(_) => AgentExecutionRead::Terminated,
                    Ok(_) => AgentExecutionRead::Other,
                };
                let delay = match agent_reconciliation_delay(observation, item.dispatched) {
                    AgentReconciliationDelay::Keep { delay, fold } => {
                        if fold {
                            self.reconciliation.succeeded(&id, now);
                        }
                        delay
                    }
                    AgentReconciliationDelay::Calculate { terminated } => {
                        Host::reconciliation_failed(&id, terminated);
                        self.reconciliation.failed(&id, now)
                    }
                    AgentReconciliationDelay::None => Duration::ZERO,
                };
                if agent_remember_retry(
                    woken,
                    delay.as_nanos(),
                    self.not_before.len(),
                    MAX_DEFERRED,
                ) {
                    // Backoff belongs to discovery, not a scarce execution slot.
                    self.not_before
                        .insert(id, (now + delay, item.turn_wait_agent));
                }
            }
            Some(TaskKind::ControlPickup) | None => {}
        }
        match result {
            Ok((_, Ok(TaskOutput::Discovered(page, interrupts_only)))) => {
                // Advance even when all rows remain blocked. Return to the
                // beginning only at the end of a successful scan; IO errors
                // retain the cursor for retry without starving later pages.
                match agent_discovery_advance(
                    interrupts_only,
                    self.cursor.as_ref(),
                    page.next,
                    page.items.len(),
                ) {
                    AgentDiscoveryAdvance::InterruptOnly(next) => self.interrupt_cursor = next,
                    AgentDiscoveryAdvance::Ordinary(next, empty) => {
                        self.interrupt_cursor = next.clone();
                        self.discovery_empty = empty;
                        self.cursor = next;
                    }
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
                    target: "cma::commands::scheduler",
                    cancelled = error.is_cancelled(),
                    panicked = error.is_panic(),
                    "Agent command task terminated unexpectedly"
                )
            }
        }
    }

    // formal: no decision — Retain the supplied owner scope and start with an empty control cursor.
    pub fn with_control_pickup(
        &mut self,
        store: Host::PickupStore,
        ownership: Option<Arc<OwnershipCoordinator>>,
    ) {
        self.pickup = Some(ControlPickup {
            store,
            ownership,
            cursor: None,
        });
    }

    // formal: core — Poll notifications and timers under the original guards and the checked scheduler wake. | agent_schedule_rules::agent_wake_after_admission
    pub async fn run(
        &mut self,
        activity: Host::Activity,
        mut shutdown: watch::Receiver<bool>,
        signals: AgentScheduleSignals,
    ) {
        let AgentScheduleSignals {
            interval,
            admitted,
            cancel_wake,
            mut turn_terminal,
        } = signals;
        self.activity = Some(activity.clone());
        let telemetry = Host::start_telemetry();
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut idle_discovery = Host::idle_discovery_ticker();
        let mut admission_pending = false;
        let control_wake = cancel_wake.as_ref().filter(|_| self.pickup.is_some());
        loop {
            Host::observe_wait(
                &activity,
                &telemetry,
                interval,
                match sandbox_schedule_wait(self.in_flight.len(), self.concurrency, self.polling) {
                    SandboxWait::ExecutionSlots => "execution_slots",
                    SandboxWait::Discovery => "discovery",
                    SandboxWait::IdleScan => "idle_scan",
                },
                self.queued.len(),
                self.in_flight.len(),
            );
            if *shutdown.borrow() {
                break;
            }
            let next_cancel_scan = self.next_cancel_scan;
            tokio::select! {
                changed = shutdown.changed() => {
                    if !sandbox_schedule_change(changed.ok().map(|()| *shutdown.borrow())) { break }
                }
                result = self.tasks.join_next_with_id(), if !self.tasks.is_empty() => {
                    if let Some(result) = result { self.completed(result); }
                }
                _ = ticker.tick() => {
                    let ordinary_due = agent_normal_tick(admitted.is_some(), self.discovery_empty);
                    self.tick(ordinary_due).await;
                }
                _ = idle_discovery.tick(), if agent_idle_tick_with(
                    admitted.is_some(),
                    self.discovery_empty,
                    || self.can_wake(),
                ) => self.poll(),
                agent = async {
                    if let Some(wake) = &mut turn_terminal {
                        wake.recv().await.ok()
                    } else {
                        std::future::pending().await
                    }
                } => {
                    if let Some(agent) = agent {
                        self.turn_terminal(&agent);
                        // A local completion only unblocks ordinary self.
                        admission_pending |= admitted.is_some();
                    }
                }
                _ = async {
                    tokio::time::sleep_until(next_cancel_scan).await;
                    notified(&cancel_wake).await;
                }, if cancel_wake.is_some() && self.can_wake_control() => {
                    if !*shutdown.borrow() {
                        if !self.poll_controls().await {
                            self.poll();
                        }
                        self.next_cancel_scan = Instant::now() + CANCEL_WAKE_SPACING;
                    }
                }
                _ = notified(&admitted), if agent_wake_after_admission(admitted.is_some(), || self.can_wake(), control_wake.is_some()) => {
                    // A peer commit can include an Interrupt. Even an idle
                    // worker's next ordinary scan can stall on other Agents.
                    admission_pending = true;
                    if let Some(wake) = control_wake {
                        wake.notify_one();
                    }
                }
            }
            if !*shutdown.borrow() {
                self.fill_slots();
                if agent_wake_after_admission(admission_pending, || self.can_wake(), false) {
                    admission_pending = false;
                    self.poll();
                }
            }
            Host::scheduled(&activity);
        }
    }

    // formal: core — Drain the same Tokio task set and terminate remaining jobs only after the checked timeout. | sandbox_scheduler_rules::sandbox_drain_expired
    pub async fn drain(&mut self, drain_timeout: Duration) {
        let drained = tokio::time::timeout(drain_timeout, async {
            while let Some(result) = self.tasks.join_next_with_id().await {
                self.completed(result);
            }
        })
        .await;
        if sandbox_drain_expired(drained) {
            tracing::warn!(
                target: "cma::commands::scheduler",
                pending = self.tasks.len(),
                "Agent command scheduler drain timed out"
            );
            self.tasks.shutdown().await;
        }
    }

    #[doc(hidden)]
    // formal: no decision — Borrow the original pending command queue for the mounted fixture.
    pub fn queued(&self) -> &VecDeque<ScheduledAgentCommand> {
        &self.queued
    }

    #[doc(hidden)]
    // formal: no decision — Pop the original FIFO front for the mounted fixture.
    pub fn take_queued_front(&mut self) -> Option<ScheduledAgentCommand> {
        self.queued.pop_front()
    }

    #[doc(hidden)]
    // formal: no decision — Borrow the original active ID set for the mounted fixture.
    pub fn in_flight(&self) -> &BTreeSet<AgentCommandId> {
        &self.in_flight
    }

    #[doc(hidden)]
    // formal: no decision — Borrow the original pacing state for the mounted fixture.
    pub fn reconciliation(&mut self) -> &mut ReconcileSchedule {
        &mut self.reconciliation
    }

    #[doc(hidden)]
    // formal: no decision — Return the retained pending-discovery flag.
    pub fn polling(&self) -> bool {
        self.polling
    }

    #[doc(hidden)]
    // formal: no decision — Project whether the original Tokio task set is nonempty.
    pub fn has_tasks(&self) -> bool {
        !self.tasks.is_empty()
    }

    #[doc(hidden)]
    // formal: no decision — Await the next result from the original Tokio task set.
    pub async fn joined(&mut self) -> Option<Result<(Id, TaskResult), JoinError>> {
        self.tasks.join_next_with_id().await
    }

    #[doc(hidden)]
    // formal: no decision — Borrow command evidence when the original task registration is a command.
    pub fn registered_command(&self, id: &Id) -> Option<&ScheduledAgentCommand> {
        match self.kinds.get(id) {
            Some(TaskKind::Command(item, _)) => Some(item),
            _ => None,
        }
    }
}
