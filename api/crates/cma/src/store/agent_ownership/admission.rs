//! Schedule the local writes that contend on Manager member documents.

use super::MongoAgentOwnership;
use crate::store::member_write_diagnostics::AdmissionTiming;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tokio::time::{timeout_at, Instant};

tokio::task_local! {
    /// The original work claim's cutoff, captured by the background publisher.
    pub(crate) static PUBLISH_CONNECTION_DEADLINE: Instant;
}

/// Cap consecutive priority turns while normal waiters are queued so sustained
/// overlapping renewals cannot starve StartAgent, Release, or rollback writes.
const MAX_CONSECUTIVE_PRIORITY_TURNS: usize = 2;
const MAX_CACHED_MEMBER_LANES: usize = 64;

#[derive(Clone, Copy)]
enum Priority {
    Maintenance,
    Interrupt,
}

#[derive(Default)]
struct State {
    held: bool,
    priority: [BTreeMap<(Instant, u64), Arc<Notify>>; 2],
    next_ticket: u64,
    normal_queue: BTreeMap<u64, (Instant, Arc<Notify>)>,
    consecutive_priority_turns: usize,
    interrupt_due: bool,
}

impl State {
    fn next(&mut self, now: Instant) -> Option<(u64, &Arc<Notify>)> {
        // Expired normal writes cannot consume a fairness turn while their
        // timeout tasks wait to be scheduled.
        while self
            .normal_queue
            .first_key_value()
            .is_some_and(|(_, (until, _))| *until <= now)
        {
            self.normal_queue.pop_first();
        }
        let normal = self
            .normal_queue
            .first_key_value()
            .map(|(&ticket, (_, ready))| (ticket, ready));
        if normal.is_some() && self.consecutive_priority_turns >= MAX_CONSECUTIVE_PRIORITY_TURNS {
            return normal;
        }
        // Give maintenance the first turn, then alternate while both classes
        // wait. Neither a renewal burst nor a stream of Stops can starve the other.
        let first = usize::from(self.interrupt_due);
        [first, 1 - first]
            .into_iter()
            .find_map(|index| {
                self.priority[index]
                    .range((
                        std::ops::Bound::Excluded((now, u64::MAX)),
                        std::ops::Bound::Unbounded,
                    ))
                    .next()
                    .map(|(&(_, ticket), ready)| (ticket, ready))
            })
            .or(normal)
    }

    // Wake only the next writer and never invoke its waker under the queue lock.
    fn handoff(mut state: std::sync::MutexGuard<'_, Self>) {
        if let Some((_, ready)) = state.next(Instant::now()) {
            let ready = Arc::clone(ready);
            drop(state);
            ready.notify_one();
        }
    }
}

struct MemberQueue {
    state: Mutex<State>,
}

impl MemberQueue {
    fn new() -> Self {
        Self {
            state: Mutex::default(),
        }
    }

    async fn acquire(
        self: &Arc<Self>,
        member: &str,
        deadline: Instant,
        priority: Option<Priority>,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        let waiter = Waiter::new(self, deadline, priority);
        timeout_at(deadline, async {
            loop {
                {
                    let mut state = self.state.lock().unwrap();
                    if !state.held
                        && state
                            .next(Instant::now())
                            .is_some_and(|(ticket, _)| ticket == waiter.ticket)
                    {
                        state.held = true;
                        state.interrupt_due = matches!(priority, Some(Priority::Maintenance))
                            && !state.priority[Priority::Interrupt as usize].is_empty();
                        state.consecutive_priority_turns =
                            if priority.is_some() && !state.normal_queue.is_empty() {
                                state.consecutive_priority_turns.saturating_add(1)
                            } else {
                                0
                            };
                        return MemberPermit {
                            member: member.to_owned(),
                            queue: self.clone(),
                            timing: None,
                        };
                    }
                }
                waiter.ready.notified().await;
            }
        })
        .await
    }
}

pub(crate) struct MemberAdmission {
    member: String,
    heartbeat: Arc<MemberQueue>,
    lanes: Mutex<BTreeMap<String, Arc<MemberQueue>>>,
    pub(super) challenges: super::renewal_batch::Challenges,
}

impl MemberAdmission {
    pub(crate) fn new(member: String) -> Self {
        let mut lanes = BTreeMap::new();
        if !member.is_empty() {
            lanes.insert(member.clone(), Arc::new(MemberQueue::new()));
        }
        Self {
            member,
            heartbeat: Arc::new(MemberQueue::new()),
            lanes: Mutex::new(lanes),
            challenges: Default::default(),
        }
    }

    fn lane(&self, member: &str) -> Arc<MemberQueue> {
        let mut lanes = self
            .lanes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(queue) = lanes.get(member) {
            return Arc::clone(queue);
        }
        if lanes.len() >= MAX_CACHED_MEMBER_LANES {
            let local = &self.member;
            lanes.retain(|id, queue| id == local || Arc::strong_count(queue) > 1);
        }
        let queue = Arc::new(MemberQueue::new());
        lanes.insert(member.to_owned(), Arc::clone(&queue));
        queue
    }

    pub(crate) async fn admit_member(
        &self,
        member: &str,
        deadline: Instant,
        operation: &'static str,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        let started = Instant::now();
        let mut timing = AdmissionTiming::start(member, operation, started, deadline);
        // Only the local heartbeat is a standalone, conditional lease extension.
        // It must wait for its own ambiguous writes, never for a business permit.
        // MongoDB still fences it against concurrent drain or expiry on the row.
        let queue = if operation == "heartbeat" && member == self.member {
            Arc::clone(&self.heartbeat)
        } else {
            self.lane(member)
        };
        let mut permit = queue.acquire(member, deadline, priority(operation)).await;
        if let Ok(permit) = &mut permit {
            if let Some(timing) = &mut timing {
                timing.acquired(Instant::now());
            }
            permit.timing = timing.take();
        }
        metrics::histogram!(
            "cma_member_write_admission_wait_seconds",
            "operation" => operation,
            "outcome" => if permit.is_ok() { "admitted" } else { "deadline" }
        )
        .record(started.elapsed().as_secs_f64());
        permit
    }

    /// Acquire permits for every unique non-empty member in deterministic sorted
    /// order so opposite-direction cross-member operations never AB-BA deadlock.
    pub(crate) async fn admit_members(
        &self,
        members: &[&str],
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Vec<MemberPermit>, tokio::time::error::Elapsed> {
        let ordered: BTreeSet<&str> = members
            .iter()
            .copied()
            .filter(|member| !member.is_empty())
            .collect();
        let mut permits = Vec::with_capacity(ordered.len());
        for member in ordered {
            permits.push(self.admit_member(member, deadline, operation).await?);
        }
        Ok(permits)
    }
}

fn priority(operation: &str) -> Option<Priority> {
    match operation {
        "heartbeat" | "drain" | "renew" | "renew_batch" | "renew_lifecycle" => {
            Some(Priority::Maintenance)
        }
        "agent_interrupt" => Some(Priority::Interrupt),
        _ => None,
    }
}

// Normal writes keep FIFO order. Each priority uses its actual store deadline
// and an arrival ticket, independent of the order in which tasks wake up.
struct Waiter<'a> {
    queue: &'a MemberQueue,
    ready: Arc<Notify>,
    ticket: u64,
    deadline: Instant,
    priority: Option<Priority>,
}

impl<'a> Waiter<'a> {
    fn new(queue: &'a MemberQueue, deadline: Instant, priority: Option<Priority>) -> Self {
        let ready = Arc::new(Notify::new());
        let mut state = queue.state.lock().unwrap();
        let ticket = state.next_ticket;
        state.next_ticket = ticket.wrapping_add(1);
        if let Some(priority) = priority {
            state.priority[priority as usize].insert((deadline, ticket), ready.clone());
        } else {
            state.normal_queue.insert(ticket, (deadline, ready.clone()));
        }
        Self {
            queue,
            ready,
            ticket,
            deadline,
            priority,
        }
    }
}

impl Drop for Waiter<'_> {
    fn drop(&mut self) {
        let mut state = self.queue.state.lock().unwrap();
        // A selected waiter can be cancelled or expire before it polls again.
        let now = Instant::now();
        let wake = !state.held
            && (self.deadline <= now
                || state
                    .next(now)
                    .is_some_and(|(ticket, _)| ticket == self.ticket));
        if let Some(priority) = self.priority {
            state.priority[priority as usize].remove(&(self.deadline, self.ticket));
        } else {
            state.normal_queue.remove(&self.ticket);
        }
        if wake {
            State::handoff(state);
        }
    }
}

pub(crate) struct MemberPermit {
    member: String,
    queue: Arc<MemberQueue>,
    timing: Option<AdmissionTiming>,
}

impl MemberPermit {
    #[cfg(test)]
    pub(in crate::store) fn waiting_writers(&self) -> usize {
        let state = self.queue.state.lock().unwrap();
        state.normal_queue.len() + state.priority.iter().map(BTreeMap::len).sum::<usize>()
    }

    pub(in crate::store) fn member(&self) -> &str {
        &self.member
    }

    pub(in crate::store) fn diagnostic_id(&self) -> Option<u64> {
        self.timing.as_ref().map(|timing| timing.id)
    }
}

impl cma_core_store::transaction_terminal::SessionPermit for MemberPermit {
    fn member(&self) -> &str {
        MemberPermit::member(self)
    }

    fn diagnostic_id(&self) -> Option<u64> {
        MemberPermit::diagnostic_id(self)
    }
}

impl Drop for MemberPermit {
    fn drop(&mut self) {
        let mut state = self.queue.state.lock().unwrap();
        state.held = false;
        State::handoff(state);
    }
}

pub(crate) enum AdmittedOpenError {
    Timeout,
    Driver(mongodb::error::Error),
}

impl AdmittedOpenError {
    pub(crate) fn into_store(self) -> layer2_core::sandbox::store::SandboxStoreError {
        match self {
            Self::Timeout => layer2_core::sandbox::store::SandboxStoreError::Unavailable(
                "member write admission deadline exceeded".into(),
            ),
            Self::Driver(error) => {
                layer2_core::sandbox::store::SandboxStoreError::Unavailable(error.to_string())
            }
        }
    }

    pub(crate) fn into_conflict(self) -> layer2_core::sandbox::store::SandboxStoreError {
        match self {
            Self::Timeout => layer2_core::sandbox::store::SandboxStoreError::Conflict,
            Self::Driver(error) => {
                layer2_core::sandbox::store::SandboxStoreError::Unavailable(error.to_string())
            }
        }
    }
}

pub(crate) async fn admit_member_update(
    members: &mongodb::Collection<mongodb::bson::Document>,
    ownership: Option<&MongoAgentOwnership>,
    member: &str,
    filter: mongodb::bson::Document,
    update: mongodb::bson::Document,
    operation: &'static str,
) -> Result<mongodb::results::UpdateResult, layer2_core::sandbox::store::SandboxStoreError> {
    let deadline = store_deadline();
    let mut last_conflict = None;
    for attempt in 0..crate::store::TRANSACTION_ATTEMPTS {
        if timeout_at(deadline, crate::store::contention_backoff(attempt))
            .await
            .is_err()
            || Instant::now() >= deadline
        {
            break;
        }
        let _permit = match ownership {
            Some(ownership) => ownership
                .admit_member_write(member, deadline, operation)
                .await
                .map_err(|_| layer2_core::sandbox::store::SandboxStoreError::Conflict)?,
            None => None,
        };
        match members.update_one(filter.clone(), update.clone()).await {
            Ok(result) => return Ok(result),
            Err(error) if crate::store::driver_code(&error) == Some(112) => {
                last_conflict = Some(error);
            }
            Err(error) => {
                return Err(layer2_core::sandbox::store::SandboxStoreError::Unavailable(
                    error.to_string(),
                ));
            }
        }
    }
    Err(last_conflict.map_or(
        layer2_core::sandbox::store::SandboxStoreError::Conflict,
        |error| layer2_core::sandbox::store::SandboxStoreError::Unavailable(error.to_string()),
    ))
}

pub(crate) fn store_deadline() -> Instant {
    Instant::now()
        + std::time::Duration::from_millis(layer2_core::agent_ownership::STORE_DEADLINE_MS)
}

pub(crate) async fn admit_session(
    client: &mongodb::Client,
    ownership: Option<&MongoAgentOwnership>,
    member: Option<&str>,
    deadline: Instant,
    operation: &'static str,
) -> Result<
    (
        crate::store::transaction_terminal::GuardedSession,
        Option<crate::store::transaction_terminal::AdmittedTransaction>,
    ),
    AdmittedOpenError,
> {
    let members: [&str; 1];
    let slice: &[&str] = match member {
        Some(member) => {
            members = [member];
            &members
        }
        None => &[],
    };
    admit_session_members(client, ownership, slice, deadline, operation).await
}

pub(crate) async fn admit_session_members(
    client: &mongodb::Client,
    ownership: Option<&MongoAgentOwnership>,
    members: &[&str],
    deadline: Instant,
    operation: &'static str,
) -> Result<
    (
        crate::store::transaction_terminal::GuardedSession,
        Option<crate::store::transaction_terminal::AdmittedTransaction>,
    ),
    AdmittedOpenError,
> {
    let permits = match ownership {
        Some(ownership) if !members.is_empty() => ownership
            .admit_member_writes(members, deadline, operation)
            .await
            .map_err(|_| AdmittedOpenError::Timeout)?,
        _ => Vec::new(),
    };
    admit_session_with_permits(client, permits, deadline).await
}

pub(crate) async fn admit_session_with_permits(
    client: &mongodb::Client,
    permits: Vec<MemberPermit>,
    deadline: Instant,
) -> Result<
    (
        crate::store::transaction_terminal::GuardedSession,
        Option<crate::store::transaction_terminal::AdmittedTransaction>,
    ),
    AdmittedOpenError,
> {
    let session = if !permits.is_empty() {
        timeout_at(deadline, client.start_session())
            .await
            .map_err(|_| AdmittedOpenError::Timeout)?
            .map_err(AdmittedOpenError::Driver)?
    } else {
        client
            .start_session()
            .await
            .map_err(AdmittedOpenError::Driver)?
    };
    let session = crate::store::transaction_terminal::GuardedSession::from(session);
    let admission = (!permits.is_empty()).then(|| {
        crate::store::transaction_terminal::AdmittedTransaction::with_permits(permits, &session)
    });
    Ok((session, admission))
}

impl MongoAgentOwnership {
    pub(crate) fn admitted_member(&self) -> Option<&str> {
        self.admission.as_ref().map(|gate| gate.member.as_str())
    }

    pub(crate) fn uses_member_admission(&self, member: &str) -> bool {
        self.admission.is_some() && !member.is_empty()
    }

    pub(super) fn local_effect(&self, member: &str) -> bool {
        !member.is_empty()
            && self
                .admission
                .as_ref()
                .is_some_and(|gate| gate.member == member)
    }

    pub(crate) async fn admit_member_write(
        &self,
        member: &str,
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Option<MemberPermit>, tokio::time::error::Elapsed> {
        let Some(gate) = self.admission.as_ref().filter(|_| !member.is_empty()) else {
            return Ok(None);
        };
        gate.admit_member(member, deadline, operation)
            .await
            .map(Some)
    }

    pub(crate) async fn admit_member_writes(
        &self,
        members: &[&str],
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Vec<MemberPermit>, tokio::time::error::Elapsed> {
        let Some(gate) = self.admission.as_ref() else {
            return Ok(Vec::new());
        };
        gate.admit_members(members, deadline, operation).await
    }
}

#[cfg(test)]
#[path = "admission_tests.rs"]
mod tests;
