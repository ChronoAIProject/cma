//! Schedule the local writes that contend on Manager member documents.

use super::MongoAgentOwnership;
use crate::store::member_write_diagnostics::AdmissionTiming;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use tokio::time::{timeout_at, Instant};

tokio::task_local! {
    /// The original work claim's cutoff, captured by the background publisher.
    pub(crate) static PUBLISH_CONNECTION_DEADLINE: Instant;
}

/// Cap consecutive priority turns while normal waiters are queued so sustained
/// overlapping renewals cannot starve StartAgent, Release, or rollback writes.
const MAX_CONSECUTIVE_PRIORITY_TURNS: usize = 2;
const MAX_CACHED_MEMBER_LANES: usize = 64;

#[derive(Default)]
struct State {
    held: bool,
    maintenance_waiting: usize,
    next_ticket: u64,
    normal_queue: VecDeque<u64>,
    consecutive_priority_turns: usize,
}

struct MemberQueue {
    state: watch::Sender<State>,
}

impl MemberQueue {
    fn new() -> Self {
        Self {
            state: watch::channel(State::default()).0,
        }
    }

    async fn acquire(
        self: &Arc<Self>,
        member: &str,
        deadline: Instant,
        maintenance: bool,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        let mut normal = (!maintenance).then(|| NormalWaiter::new(self));
        let _maintenance = maintenance.then(|| MaintenanceWaiter::new(self));
        let mut changes = self.state.subscribe();
        timeout_at(deadline, async {
            loop {
                let ticket = normal.as_ref().and_then(|waiter| waiter.ticket);
                if Instant::now() < deadline
                    && self.state.send_if_modified(|state| {
                        if state.held {
                            return false;
                        }
                        if maintenance {
                            if !state.normal_queue.is_empty()
                                && state.consecutive_priority_turns
                                    >= MAX_CONSECUTIVE_PRIORITY_TURNS
                            {
                                return false;
                            }
                            state.held = true;
                            state.consecutive_priority_turns =
                                state.consecutive_priority_turns.saturating_add(1);
                            return true;
                        }
                        let Some(ticket) = ticket else {
                            return false;
                        };
                        let priority_must_yield =
                            state.consecutive_priority_turns >= MAX_CONSECUTIVE_PRIORITY_TURNS;
                        if state.normal_queue.front() != Some(&ticket)
                            || (state.maintenance_waiting > 0 && !priority_must_yield)
                        {
                            return false;
                        }
                        state.held = true;
                        state.normal_queue.pop_front();
                        state.consecutive_priority_turns = 0;
                        true
                    })
                {
                    if let Some(waiter) = &mut normal {
                        waiter.ticket = None;
                    }
                    return MemberPermit {
                        member: member.to_owned(),
                        queue: self.clone(),
                        timing: None,
                    };
                }
                if Instant::now() >= deadline {
                    std::future::pending::<()>().await;
                }
                changes
                    .changed()
                    .await
                    .expect("member admission still owns the sender");
            }
        })
        .await
    }
}

pub(crate) struct MemberAdmission {
    member: String,
    lanes: Mutex<BTreeMap<String, Arc<MemberQueue>>>,
}

impl MemberAdmission {
    pub(crate) fn new(member: String) -> Self {
        let mut lanes = BTreeMap::new();
        if !member.is_empty() {
            lanes.insert(member.clone(), Arc::new(MemberQueue::new()));
        }
        Self {
            member,
            lanes: Mutex::new(lanes),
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

    #[cfg(test)]
    async fn acquire(
        self: &Arc<Self>,
        deadline: Instant,
        maintenance: bool,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        self.acquire_for(&self.member, deadline, maintenance).await
    }

    async fn acquire_for(
        &self,
        member: &str,
        deadline: Instant,
        maintenance: bool,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        let queue = self.lane(member);
        queue.acquire(member, deadline, maintenance).await
    }

    pub(crate) async fn admit_member(
        &self,
        member: &str,
        deadline: Instant,
        operation: &'static str,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        let started = Instant::now();
        let mut timing = AdmissionTiming::start(member, operation, started, deadline);
        let maintenance = is_priority_operation(operation);
        let mut permit = self.acquire_for(member, deadline, maintenance).await;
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

fn is_priority_operation(operation: &str) -> bool {
    matches!(
        operation,
        "heartbeat" | "drain" | "renew" | "renew_batch" | "renew_lifecycle"
    )
}

struct MaintenanceWaiter<'a>(&'a MemberQueue);

impl<'a> MaintenanceWaiter<'a> {
    fn new(queue: &'a MemberQueue) -> Self {
        queue
            .state
            .send_modify(|state| state.maintenance_waiting += 1);
        Self(queue)
    }
}

impl Drop for MaintenanceWaiter<'_> {
    fn drop(&mut self) {
        self.0
            .state
            .send_modify(|state| state.maintenance_waiting -= 1);
    }
}

struct NormalWaiter<'a> {
    queue: &'a MemberQueue,
    ticket: Option<u64>,
}

impl<'a> NormalWaiter<'a> {
    fn new(queue: &'a MemberQueue) -> Self {
        let mut assigned = 0;
        queue.state.send_modify(|state| {
            assigned = state.next_ticket;
            state.next_ticket = state.next_ticket.wrapping_add(1);
            state.normal_queue.push_back(assigned);
        });
        Self {
            queue,
            ticket: Some(assigned),
        }
    }
}

impl Drop for NormalWaiter<'_> {
    fn drop(&mut self) {
        if let Some(ticket) = self.ticket.take() {
            self.queue.state.send_if_modified(|state| {
                let before = state.normal_queue.len();
                state.normal_queue.retain(|queued| *queued != ticket);
                state.normal_queue.len() != before
            });
        }
    }
}

pub(crate) struct MemberPermit {
    member: String,
    queue: Arc<MemberQueue>,
    timing: Option<AdmissionTiming>,
}

impl MemberPermit {
    pub(in crate::store) fn member(&self) -> &str {
        &self.member
    }

    pub(in crate::store) fn diagnostic_id(&self) -> Option<u64> {
        self.timing.as_ref().map(|timing| timing.id)
    }
}

impl Drop for MemberPermit {
    fn drop(&mut self) {
        self.queue.state.send_modify(|state| state.held = false);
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
        mongodb::ClientSession,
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
        mongodb::ClientSession,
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
        mongodb::ClientSession,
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
