//! Schedule the local writes that contend on Manager member documents.

use super::challenge_renewal::Challenges;
use super::member_timing::AdmissionTiming;
use super::member_turns::{
    departure_wakes_next, lane_is_kept, lanes_are_full, member_is_free, member_is_local,
    member_is_named, member_needs_permit, next_ticket, ticket_after, turn_is_available,
    turn_state_after, uses_heartbeat_lane, waiter_is_live, write_priority, Priority, TurnState,
    WaitingTickets,
};
use super::remaining_ns;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tokio::time::{error::Elapsed, timeout_at, Instant};

pub use super::member_session::{
    admit_member_update, admit_session, admit_session_members, admit_session_with_permits,
    store_deadline, AdmittedOpenError, AdmittedSession, MemberWriteError,
};

tokio::task_local! {
    /// The original work claim's cutoff, captured by the background publisher.
    pub static PUBLISH_CONNECTION_DEADLINE: Instant;
}

type PriorityLane = BTreeMap<(Instant, u64), Arc<Notify>>;

#[derive(Default)]
struct State {
    held: bool,
    priority: [PriorityLane; 2],
    next_ticket: u64,
    normal_queue: BTreeMap<u64, (Instant, Arc<Notify>)>,
    turns: TurnState,
}

// formal: core — Take the earliest deadline after the sample, then the earliest arrival. | BTreeMap | The key orders the lane and the range skips older deadlines. | agent_ownership::member_turns::waiter_is_live
fn first_live(lane: &PriorityLane, now: Instant) -> Option<(u64, &Arc<Notify>)> {
    let (&(until, ticket), ready) = lane
        .range((
            std::ops::Bound::Excluded((now, u64::MAX)),
            std::ops::Bound::Unbounded,
        ))
        .next()?;
    if waiter_is_live(remaining_ns(until, now)) {
        Some((ticket, ready))
    } else {
        None
    }
}

impl State {
    // formal: core — Drop expired normal waiters, then select the next live ticket. | BTreeMap and tokio clock | Each queue is ordered by its own key. | agent_ownership::member_turns::next_ticket
    fn next(&mut self, now: Instant) -> Option<(u64, &Arc<Notify>)> {
        // Expired normal writes cannot consume a fairness turn while their
        // timeout tasks wait to be scheduled.
        while self
            .normal_queue
            .first_key_value()
            .is_some_and(|(_, (until, _))| !waiter_is_live(remaining_ns(*until, now)))
        {
            self.normal_queue.pop_first();
        }
        let normal = self
            .normal_queue
            .first_key_value()
            .map(|(&ticket, (_, ready))| (ticket, ready));
        let maintenance = first_live(&self.priority[Priority::Maintenance as usize], now);
        let interrupt = first_live(&self.priority[Priority::Interrupt as usize], now);
        // Give maintenance the first turn, then alternate while both classes
        // wait. Neither a renewal burst nor a stream of Stops can starve the other.
        let ticket = |waiter: Option<(u64, &Arc<Notify>)>| waiter.map(|(ticket, _)| ticket);
        let next = next_ticket(
            &WaitingTickets {
                normal: ticket(normal),
                maintenance: ticket(maintenance),
                interrupt: ticket(interrupt),
            },
            &self.turns,
        )?;
        [normal, maintenance, interrupt]
            .into_iter()
            .flatten()
            .find(|(ticket, _)| *ticket == next)
    }

    // formal: core — Look up the next ticket, and drop expired waiters, only while member_is_free. | BTreeMap and tokio clock | The caller holds the queue lock. | agent_ownership::member_turns::member_is_free
    fn next_if_free(&mut self, now: Instant) -> Option<u64> {
        if !member_is_free(self.held) {
            return None;
        }
        self.next(now).map(|(ticket, _)| ticket)
    }

    // Wake only the next writer and never invoke its waker under the queue lock.
    // formal: core — Notify the waiter of the next ticket after releasing the lock. | mutex guard and notify | The caller has left the queue or freed the member. | agent_ownership::member_turns::next_ticket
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
    // formal: no decision — Start with an empty queue.
    fn new() -> Self {
        Self {
            state: Mutex::default(),
        }
    }

    // formal: core — Hold the member once this waiter's ticket is next and record the state from turn_state_after. | mutex and notify | The lock covers selection and grant. | agent_ownership::member_turns::turn_is_available
    async fn turn(self: &Arc<Self>, member: &str, waiter: &Waiter<'_>) -> MemberPermit {
        loop {
            {
                let mut state = self.state.lock().unwrap();
                let held = state.held;
                let next = state.next_if_free(Instant::now());
                if turn_is_available(held, next, waiter.ticket) {
                    state.held = true;
                    state.turns = turn_state_after(
                        waiter.priority,
                        state.priority[Priority::Interrupt as usize].len(),
                        state.normal_queue.len(),
                        state.turns.priority_turns,
                    );
                    return MemberPermit {
                        member: member.to_owned(),
                        queue: self.clone(),
                        timing: None,
                    };
                }
            }
            waiter.ready.notified().await;
        }
    }

    // formal: core — Join the queue under the next arrival number and wait for the turn until the deadline. | tokio timeout | The waiter leaves the queue when it is dropped. | agent_ownership::member_turns::ticket_after
    async fn acquire(
        self: &Arc<Self>,
        member: &str,
        deadline: Instant,
        priority: Option<Priority>,
    ) -> Result<MemberPermit, Elapsed> {
        let waiter = Waiter::new(self, deadline, priority);
        timeout_at(deadline, self.turn(member, &waiter)).await
    }
}

pub struct MemberAdmission {
    member: String,
    heartbeat: Arc<MemberQueue>,
    lanes: Mutex<BTreeMap<String, Arc<MemberQueue>>>,
    challenges: Challenges,
}

impl MemberAdmission {
    // formal: core — Create the local member's lane when it has a name. | BTreeMap | One lane exists for each member name. | agent_ownership::member_turns::member_is_named
    pub fn new(member: String) -> Self {
        let mut lanes = BTreeMap::new();
        if member_is_named(&member) {
            lanes.insert(member.clone(), Arc::new(MemberQueue::new()));
        }
        Self {
            member,
            heartbeat: Arc::new(MemberQueue::new()),
            lanes: Mutex::new(lanes),
            challenges: Default::default(),
        }
    }

    // formal: no decision — Borrow the local member's name.
    pub fn member(&self) -> &str {
        &self.member
    }

    // formal: no decision — Borrow the renewals that wait for one shared write.
    pub fn challenges(&self) -> &Challenges {
        &self.challenges
    }

    // formal: core — Reuse the member's lane, or clear the lanes that lanes_are_full and lane_is_kept release and add one. | mutex and Arc count | The lock covers the count and the new entry. | agent_ownership::member_turns::lanes_are_full
    fn lane(&self, member: &str) -> Arc<MemberQueue> {
        let mut lanes = self
            .lanes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(queue) = lanes.get(member) {
            return Arc::clone(queue);
        }
        if lanes_are_full(lanes.len()) {
            let local = &self.member;
            lanes.retain(|id, queue| lane_is_kept(id, local, Arc::strong_count(queue)));
        }
        let queue = Arc::new(MemberQueue::new());
        lanes.insert(member.to_owned(), Arc::clone(&queue));
        queue
    }

    // formal: core — Choose the lane, wait for a turn in the class from write_priority and record the wait. | tokio clock and metrics | The operation name is fixed by its caller. | agent_ownership::member_turns::uses_heartbeat_lane
    pub async fn admit_member(
        &self,
        member: &str,
        deadline: Instant,
        operation: &'static str,
    ) -> Result<MemberPermit, Elapsed> {
        let started = Instant::now();
        let mut timing = AdmissionTiming::start(member, operation, started, deadline);
        // Only the local heartbeat is a standalone, conditional lease extension.
        // It must wait for its own ambiguous writes, never for a business permit.
        // MongoDB still fences it against concurrent drain or expiry on the row.
        let queue = if uses_heartbeat_lane(operation, member, &self.member) {
            Arc::clone(&self.heartbeat)
        } else {
            self.lane(member)
        };
        let mut permit = queue
            .acquire(member, deadline, write_priority(operation))
            .await;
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
    // formal: core — Admit each named member once, in name order. | BTreeSet | The set sorts the names and removes repeats. | agent_ownership::member_turns::member_is_named
    pub async fn admit_members(
        &self,
        members: &[&str],
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Vec<MemberPermit>, Elapsed> {
        let mut ordered = BTreeSet::new();
        for &member in members {
            if member_is_named(member) {
                ordered.insert(member);
            }
        }
        let mut permits = Vec::with_capacity(ordered.len());
        for member in ordered {
            permits.push(self.admit_member(member, deadline, operation).await?);
        }
        Ok(permits)
    }
}

/// Whether a write to this member waits for a local permit.
// formal: core — Require admission only while it is enabled and for a named member. | agent_ownership::member_turns::member_needs_permit
pub fn uses_admission(admission: Option<&MemberAdmission>, member: &str) -> bool {
    member_needs_permit(member, admission.map(MemberAdmission::member))
}

/// Whether the member is this process's own admitted member.
// formal: core — Compare the member with the admitted local name. | agent_ownership::member_turns::member_is_local
pub fn is_local_member(admission: Option<&MemberAdmission>, member: &str) -> bool {
    member_is_local(member, admission.map(MemberAdmission::member))
}

/// Wait for one member's permit, or return none when no admission applies.
// formal: core — Skip admission for a disabled gate or an unnamed member. | tokio timeout | The gate waits on its own queue. | agent_ownership::member_turns::member_needs_permit
pub async fn admit_write(
    admission: Option<&MemberAdmission>,
    member: &str,
    deadline: Instant,
    operation: &'static str,
) -> Result<Option<MemberPermit>, Elapsed> {
    let needed = uses_admission(admission, member);
    match admission {
        Some(gate) if needed => gate
            .admit_member(member, deadline, operation)
            .await
            .map(Some),
        _ => Ok(None),
    }
}

/// Wait for every named member's permit, or return none without a gate.
// formal: core — Ask the gate for permits only if at least one member needs one. | tokio timeout | The gate waits on its own queues. | agent_ownership::member_turns::member_needs_permit
pub async fn admit_writes(
    admission: Option<&MemberAdmission>,
    members: &[&str],
    deadline: Instant,
    operation: &'static str,
) -> Result<Vec<MemberPermit>, Elapsed> {
    let mut needed = false;
    for member in members {
        needed |= uses_admission(admission, member);
    }
    match admission {
        Some(gate) if needed => gate.admit_members(members, deadline, operation).await,
        _ => Ok(Vec::new()),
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
    // formal: core — Join the queue of the supplied class under the next arrival number. | mutex and BTreeMap | The lock covers the number and the new entry. | agent_ownership::member_turns::ticket_after
    fn new(queue: &'a MemberQueue, deadline: Instant, priority: Option<Priority>) -> Self {
        let ready = Arc::new(Notify::new());
        let mut state = queue.state.lock().unwrap();
        let ticket = state.next_ticket;
        state.next_ticket = ticket_after(ticket);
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
    // formal: core — Leave the queue and pass on a turn that was already this waiter's. | mutex and tokio clock | The lock covers selection and removal. | agent_ownership::member_turns::departure_wakes_next
    fn drop(&mut self) {
        let mut state = self.queue.state.lock().unwrap();
        // A selected waiter can be cancelled or expire before it polls again.
        let now = Instant::now();
        let held = state.held;
        let next = state.next_if_free(now);
        let wake = departure_wakes_next(held, remaining_ns(self.deadline, now), next, self.ticket);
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

pub struct MemberPermit {
    member: String,
    queue: Arc<MemberQueue>,
    timing: Option<AdmissionTiming>,
}

impl MemberPermit {
    /// Tests of the transaction owner count the writers behind a held permit.
    #[doc(hidden)]
    // formal: no decision — Count the waiters of every class.
    pub fn waiting_writers(&self) -> usize {
        let state = self.queue.state.lock().unwrap();
        state.normal_queue.len() + state.priority.iter().map(BTreeMap::len).sum::<usize>()
    }

    // formal: no decision — Borrow the admitted member's name.
    pub fn member(&self) -> &str {
        &self.member
    }

    // formal: no decision — Return the diagnostic number while records are enabled.
    pub fn diagnostic_id(&self) -> Option<u64> {
        self.timing.as_ref().map(|timing| timing.id)
    }
}

impl Drop for MemberPermit {
    // formal: core — Free the member and wake the waiter of the next ticket. | mutex and notify | The lock covers the release and the selection. | agent_ownership::member_turns::next_ticket
    fn drop(&mut self) {
        let mut state = self.queue.state.lock().unwrap();
        state.held = false;
        State::handoff(state);
    }
}

#[cfg(test)]
#[path = "member_admission_tests.rs"]
mod tests;
