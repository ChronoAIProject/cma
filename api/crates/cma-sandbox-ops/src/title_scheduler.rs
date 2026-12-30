//! Independently bounded title work discovered from durable, cursor-paged logs.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use layer2_core::sandbox::store::{Page, PageRequest};
use layer2_core::sandbox::{AgentTitleOutcome, AgentTitleServiceError};
use layer2_core::AgentId;
use tokio::sync::watch;
use tokio::task::{Id, JoinError, JoinHandle, JoinSet};
use tokio::time::{Instant, MissedTickBehavior};
const START_INTERVAL: Duration = Duration::from_secs(10);

use crate::lifecycle_admission_rules::lifecycle_task_capacity;
use crate::title_schedule_rules::{
    title_discovery_allowed, title_failure_label, title_queue_indices, title_start_allowed,
    TitleFailure, PAGE_SIZE,
};
const CONCURRENCY: usize = 4;
const POLL_INTERVAL: Duration = Duration::from_secs(5);
const QUERY_TIMEOUT: Duration = Duration::from_secs(5);
const WORK_TIMEOUT: Duration = Duration::from_secs(35);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(3);

#[async_trait::async_trait]
pub trait TitleScheduleWork: Send + Sync {
    async fn candidates(&self, page: &PageRequest)
        -> Result<Page<AgentId>, AgentTitleServiceError>;
    async fn run_one(
        self: Arc<Self>,
        id: &AgentId,
    ) -> Result<AgentTitleOutcome, AgentTitleServiceError>;
}

pub struct AgentTitleScheduler {
    worker: Arc<dyn TitleScheduleWork>,
    concurrency: usize,
    poll_interval: Duration,
    drain_timeout: Duration,
    start_interval: Duration,
}

impl AgentTitleScheduler {
    // formal: no decision — Retain the worker and install the fixed scheduler settings
    pub fn new(worker: Arc<dyn TitleScheduleWork>) -> Self {
        Self {
            worker,
            concurrency: CONCURRENCY,
            poll_interval: POLL_INTERVAL,
            drain_timeout: DRAIN_TIMEOUT,
            start_interval: START_INTERVAL,
        }
    }

    // formal: blocked — The Tokio ticker, shutdown watch and join effects execute the proved title discovery, queue and start rules. | title_scheduler::tests::shutdown_drains_only_started_titles_and_cancels_blocked_children
    pub fn spawn(self, mut shutdown: watch::Receiver<bool>) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut work = ScheduledTitles::new(self.worker, self.concurrency, self.start_interval);
            let mut ticker = tokio::time::interval(self.poll_interval);
            ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                if *shutdown.borrow() {
                    break;
                }
                tokio::select! {
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() { break; }
                    }
                    result = work.tasks.join_next_with_id(), if !work.tasks.is_empty() => {
                        if let Some(result) = result { work.completed(result); }
                    }
                    _ = ticker.tick() => work.poll(),
                }
                if !*shutdown.borrow() {
                    work.fill_slots(Instant::now);
                }
            }
            if tokio::time::timeout(self.drain_timeout, async {
                while let Some(result) = work.tasks.join_next_with_id().await {
                    work.completed(result);
                }
            })
            .await
            .is_err()
            {
                tracing::warn!(
                    pending = work.tasks.len(),
                    "agent title scheduler drain timed out"
                );
                work.tasks.shutdown().await;
            }
        })
    }
}

enum TaskKind {
    Query,
    Agent(AgentId),
}
enum TaskOutput {
    Page(Page<AgentId>),
    Complete,
}
type TaskResult = Result<TaskOutput, &'static str>;

struct ScheduledTitles {
    worker: Arc<dyn TitleScheduleWork>,
    concurrency: usize,
    tasks: JoinSet<TaskResult>,
    kinds: HashMap<Id, TaskKind>,
    in_flight: BTreeSet<AgentId>,
    queued: VecDeque<AgentId>,
    cursor: Option<String>,
    querying: bool,
    start_interval: Duration,
    next_start: Instant,
}

impl ScheduledTitles {
    // formal: blocked — Sample the Tokio monotonic clock and initialize the empty cursor and task collections. | title_scheduler::tests::historical_backfill_admits_at_most_one_title_per_ten_seconds
    fn new(
        worker: Arc<dyn TitleScheduleWork>,
        concurrency: usize,
        start_interval: Duration,
    ) -> Self {
        Self {
            worker,
            concurrency,
            tasks: JoinSet::new(),
            kinds: HashMap::new(),
            in_flight: BTreeSet::new(),
            queued: VecDeque::new(),
            cursor: None,
            querying: false,
            start_interval,
            next_start: Instant::now(),
        }
    }

    // formal: blocked — The JoinSet and store futures spawn the query selected by title_discovery_allowed. | title_scheduler::tests::slow_discovery_is_single_flight_and_shutdown_cancels_owned_tasks
    fn poll(&mut self) {
        if !title_discovery_allowed(
            self.querying,
            self.queued.is_empty(),
            self.in_flight.len(),
            self.concurrency,
        ) {
            return;
        }
        let worker = Arc::clone(&self.worker);
        let page = PageRequest::new(PAGE_SIZE, self.cursor.clone()).expect("bounded title page");
        let task = self.tasks.spawn(async move {
            tokio::time::timeout(QUERY_TIMEOUT, worker.candidates(&page))
                .await
                .map_err(|_| "title discovery timed out")?
                .map(TaskOutput::Page)
                .map_err(|_| "title discovery failed")
        });
        self.kinds.insert(task.id(), TaskKind::Query);
        self.querying = true;
    }

    // formal: blocked — lifecycle_task_capacity gates the Tokio clock observation before title_start_allowed checks the start cutoff. The JoinSet and set insertion supply local work custody. | title_scheduler::tests::saturated_slots_do_not_sample_the_clock_until_completion
    fn fill_slots(&mut self, now: impl Fn() -> Instant) {
        while lifecycle_task_capacity(self.in_flight.len(), self.concurrency) {
            if !title_start_allowed(
                self.in_flight.len(),
                self.concurrency,
                now() >= self.next_start,
            ) {
                break;
            }
            let Some(id) = self.queued.pop_front() else {
                break;
            };
            if !self.in_flight.insert(id.clone()) {
                continue;
            }
            self.next_start = now() + self.start_interval;
            let worker = Arc::clone(&self.worker);
            let work_id = id.clone();
            let task = self.tasks.spawn(async move {
                tokio::time::timeout(WORK_TIMEOUT, worker.run_one(&work_id))
                    .await
                    .map_err(|_| "title work timed out")?
                    .map(|_| TaskOutput::Complete)
                    .map_err(failure_reason)
            });
            self.kinds.insert(task.id(), TaskKind::Agent(id));
        }
    }

    // formal: blocked — JoinSet result and task-ID map supply completion, then title_queue_prefix bounds the original page before filtering retained work. | title_scheduler::tests::empty_eligible_pages_keep_the_raw_cursor_and_finish_the_scan
    fn completed(&mut self, result: Result<(Id, TaskResult), JoinError>) {
        let id = match &result {
            Ok((id, _)) => *id,
            Err(error) => error.id(),
        };
        match self.kinds.remove(&id) {
            Some(TaskKind::Query) => self.querying = false,
            Some(TaskKind::Agent(id)) => {
                self.in_flight.remove(&id);
            }
            None => {}
        }
        match result {
            Ok((_, Ok(TaskOutput::Page(page)))) => {
                // Empty eligible pages still advance across the raw Agent collection.
                self.cursor = page.next;
                let page_ids: Vec<_> = page
                    .items
                    .iter()
                    .take(PAGE_SIZE.into())
                    .map(AgentId::as_str)
                    .collect();
                let in_flight: Vec<_> = self.in_flight.iter().map(AgentId::as_str).collect();
                self.queued = title_queue_indices(&page_ids, &in_flight)
                    .into_iter()
                    .map(|index| page.items[index].clone())
                    .collect();
            }
            Ok((_, Ok(TaskOutput::Complete))) => {}
            Ok((_, Err(reason))) => tracing::warn!(reason, "agent title task deferred"),
            Err(_) => tracing::warn!("agent title task terminated unexpectedly"),
        }
    }
}

/// A bounded, content-free class for the deferral log (#2266).
// formal: blocked — Project only the Layer 2 error tag past the opaque store and budget payloads. title_failure_label proves the stable redacted label. | title_scheduler::tests::all_title_refusals_emit_their_stable_redacted_deferral_labels
fn failure_reason(error: AgentTitleServiceError) -> &'static str {
    let failure = match error {
        AgentTitleServiceError::InvalidHolder => TitleFailure::InvalidHolder,
        AgentTitleServiceError::InconsistentEvidence => TitleFailure::InconsistentEvidence,
        AgentTitleServiceError::GenerationUnavailable => TitleFailure::GenerationUnavailable,
        AgentTitleServiceError::EffectUnknown => TitleFailure::EffectUnknown,
        AgentTitleServiceError::Budget(_) => TitleFailure::Budget,
        AgentTitleServiceError::Store(_) => TitleFailure::Store,
    };
    title_failure_label(failure)
}

#[cfg(test)]
#[path = "title_scheduler_tests.rs"]
mod tests;
