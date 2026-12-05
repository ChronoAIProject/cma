//! Schedule the local writes that contend on one Manager's member document.

use super::coalescing::{ChallengeWaiter, RenewalRequest};
use super::{MongoAgentOwnership, OwnershipToken};
use crate::store::member_write_diagnostics::AdmissionTiming;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::{sleep_until, timeout_at, Instant};

mod renewal_queue;

tokio::task_local! {
    /// The original work claim's cutoff, captured by the background publisher.
    pub(crate) static PUBLISH_CONNECTION_DEADLINE: Instant;
}

// Leave room for the batch writes, readback and majority commit when ranking.
const BATCH_SERVICE_RESERVE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Default)]
struct State {
    held: bool,
    maintenance_waiting: usize,
}

pub(super) struct MemberAdmission {
    member: String,
    state: watch::Sender<State>,
    ordered: Option<Mutex<DeadlineQueue>>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum QueueKey {
    Maintenance(Instant, u64),
    Publication(u64),
}

#[derive(Clone, Copy)]
enum WriteClass {
    Publication,
    Maintenance,
    RenewalBatch,
}

#[derive(Default)]
struct DeadlineQueue {
    held: bool,
    sequence: u64,
    waiters: BTreeMap<QueueKey, Instant>,
    maintenance_by_eligibility: BTreeMap<(Instant, u64), QueueKey>,
    renewals: BTreeMap<QueueKey, RenewalRequest>,
}

impl DeadlineQueue {
    fn insert(
        &mut self,
        class: WriteClass,
        deadline: Instant,
        eligible_until: Instant,
    ) -> QueueKey {
        let sequence = self.sequence;
        self.sequence += 1;
        let key = match class {
            WriteClass::Publication => QueueKey::Publication(sequence),
            WriteClass::Maintenance => QueueKey::Maintenance(deadline, sequence),
            WriteClass::RenewalBatch => QueueKey::Maintenance(
                deadline
                    .checked_sub(BATCH_SERVICE_RESERVE)
                    .unwrap_or(deadline),
                sequence,
            ),
        };
        self.waiters.insert(key, eligible_until);
        if let QueueKey::Maintenance(..) = key {
            self.maintenance_by_eligibility
                .insert((eligible_until, sequence), key);
        }
        key
    }

    fn remove(&mut self, key: QueueKey) -> bool {
        self.renewals.remove(&key);
        let Some(eligible_until) = self.waiters.remove(&key) else {
            return false;
        };
        if let QueueKey::Maintenance(_, sequence) = key {
            self.maintenance_by_eligibility
                .remove(&(eligible_until, sequence));
        }
        true
    }

    fn next(&mut self, now: Instant) -> Option<(QueueKey, Instant)> {
        while let Some((&(until, _), &key)) = self.maintenance_by_eligibility.first_key_value() {
            if until > now {
                break;
            }
            self.remove(key);
        }
        while self
            .waiters
            .first_key_value()
            .is_some_and(|(_, until)| *until <= now)
        {
            // Expired maintenance was removed from both indexes above.
            self.waiters.pop_first();
        }
        let (&ranked, &ranked_until) = self.waiters.first_key_value()?;
        let Some((&(until, _), &earliest)) = self.maintenance_by_eligibility.first_key_value()
        else {
            return Some((ranked, ranked_until));
        };
        if until <= now + BATCH_SERVICE_RESERVE {
            return Some((earliest, until));
        }
        // Reconsider an unclaimed turn when its eligibility expires or the
        // next maintenance waiter becomes urgent.
        Some((ranked, ranked_until.min(until - BATCH_SERVICE_RESERVE)))
    }
}

impl MemberAdmission {
    #[cfg(test)]
    pub(super) fn new(member: String) -> Self {
        Self::with_deadline_ordering(member, false)
    }

    pub(super) fn with_deadline_ordering(member: String, enabled: bool) -> Self {
        Self {
            member,
            state: watch::channel(State::default()).0,
            ordered: enabled.then(|| Mutex::new(DeadlineQueue::default())),
        }
    }

    #[cfg(test)]
    async fn acquire(
        self: &Arc<Self>,
        deadline: Instant,
        maintenance: bool,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        let class = if maintenance {
            WriteClass::Maintenance
        } else {
            WriteClass::Publication
        };
        self.acquire_before(deadline, deadline, class).await
    }

    #[cfg(test)]
    async fn acquire_before(
        self: &Arc<Self>,
        deadline: Instant,
        eligible_until: Instant,
        class: WriteClass,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        self.acquire_request(deadline, eligible_until, class, RenewalRequest::Ordinary)
            .await
    }

    async fn acquire_request(
        self: &Arc<Self>,
        deadline: Instant,
        eligible_until: Instant,
        class: WriteClass,
        renewal: RenewalRequest,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        if let Some(queue) = &self.ordered {
            return self
                .acquire_ordered(queue, deadline, eligible_until, class, renewal)
                .await;
        }
        let maintenance = !matches!(class, WriteClass::Publication);
        let mut changes = self.state.subscribe();
        let _waiter = maintenance.then(|| MaintenanceWaiter::new(self));
        timeout_at(deadline, async {
            loop {
                if Instant::now() < deadline
                    && self.state.send_if_modified(|state| {
                        if state.held || (!maintenance && state.maintenance_waiting > 0) {
                            return false;
                        }
                        state.held = true;
                        true
                    })
                {
                    return MemberPermit(self.clone(), None, Vec::new());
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

    async fn acquire_ordered(
        self: &Arc<Self>,
        queue: &Mutex<DeadlineQueue>,
        deadline: Instant,
        eligible_until: Instant,
        class: WriteClass,
        renewal: RenewalRequest,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        let mut changes = self.state.subscribe();
        timeout_at(eligible_until, async {
            let (key, changed) = {
                let mut queue = queue.lock().unwrap();
                let key = queue.insert(class, deadline, eligible_until);
                if !matches!(renewal, RenewalRequest::Ordinary) {
                    queue.renewals.insert(key, renewal);
                }
                (key, !queue.held)
            };
            let _registration = DeadlineWaiter {
                admission: self,
                queue,
                key,
            };
            if changed {
                self.state.send_modify(|_| {});
            }

            loop {
                let wake_at = {
                    let mut queue = queue.lock().unwrap();
                    let now = Instant::now();
                    if !queue.held {
                        if let Some((first, transition)) = queue.select(now) {
                            if first == key {
                                let covered = queue.take_covered_challenges(key, now);
                                queue.remove(key);
                                queue.held = true;
                                return MemberPermit(self.clone(), None, covered);
                            }
                            transition
                        } else {
                            eligible_until
                        }
                    } else {
                        eligible_until
                    }
                };
                if Instant::now() >= eligible_until {
                    std::future::pending::<()>().await;
                }
                tokio::select! {
                    result = changes.changed() => {
                        result.expect("member admission still owns the sender");
                    }
                    _ = sleep_until(wake_at) => {}
                }
            }
        })
        .await
    }
}

struct DeadlineWaiter<'a> {
    admission: &'a MemberAdmission,
    queue: &'a Mutex<DeadlineQueue>,
    key: QueueKey,
}

impl Drop for DeadlineWaiter<'_> {
    fn drop(&mut self) {
        let changed = {
            let mut queue = self.queue.lock().unwrap();
            queue.remove(self.key) && !queue.held
        };
        if changed {
            self.admission.state.send_modify(|_| {});
        }
    }
}

struct MaintenanceWaiter<'a>(&'a MemberAdmission);

impl<'a> MaintenanceWaiter<'a> {
    fn new(admission: &'a MemberAdmission) -> Self {
        admission
            .state
            .send_modify(|state| state.maintenance_waiting += 1);
        Self(admission)
    }
}

impl Drop for MaintenanceWaiter<'_> {
    fn drop(&mut self) {
        self.0
            .state
            .send_modify(|state| state.maintenance_waiting -= 1);
    }
}

pub(in crate::store) struct MemberPermit(
    Arc<MemberAdmission>,
    Option<AdmissionTiming>,
    Vec<ChallengeWaiter>,
);

impl MemberPermit {
    pub(in crate::store) fn diagnostic_id(&self) -> Option<u64> {
        self.1.as_ref().map(|timing| timing.id)
    }

    pub(super) fn take_challenges(&mut self) -> Vec<ChallengeWaiter> {
        std::mem::take(&mut self.2)
    }
}

impl Drop for MemberPermit {
    fn drop(&mut self) {
        if let Some(queue) = &self.0.ordered {
            queue.lock().unwrap().held = false;
            self.0.state.send_modify(|_| {});
        } else {
            self.0.state.send_modify(|state| state.held = false);
        }
    }
}

impl MongoAgentOwnership {
    pub(in crate::store) fn uses_member_admission(&self, member: &str) -> bool {
        self.admission
            .as_ref()
            .is_some_and(|gate| gate.member == member)
    }

    pub(super) fn orders_member_writes_by_deadline(&self, member: &str) -> bool {
        self.admission
            .as_ref()
            .is_some_and(|gate| gate.member == member && gate.ordered.is_some())
    }

    pub(in crate::store) async fn admit_member_write(
        &self,
        member: &str,
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Option<MemberPermit>, tokio::time::error::Elapsed> {
        self.admit_member_write_before(member, deadline, deadline, operation)
            .await
    }

    pub(super) async fn admit_member_write_before(
        &self,
        member: &str,
        deadline: Instant,
        eligible_until: Instant,
        operation: &'static str,
    ) -> Result<Option<MemberPermit>, tokio::time::error::Elapsed> {
        self.admit_member_request(
            member,
            deadline,
            eligible_until,
            operation,
            RenewalRequest::Ordinary,
        )
        .await
    }

    pub(super) async fn admit_batch_renewal(
        &self,
        member: &str,
        deadline: Instant,
        tokens: Option<Arc<[OwnershipToken]>>,
    ) -> Result<Option<MemberPermit>, tokio::time::error::Elapsed> {
        self.admit_member_request(
            member,
            deadline,
            deadline,
            "renew_batch",
            tokens.map_or(RenewalRequest::Ordinary, RenewalRequest::Batch),
        )
        .await
    }

    pub(super) async fn admit_member_request(
        &self,
        member: &str,
        deadline: Instant,
        eligible_until: Instant,
        operation: &'static str,
        renewal: RenewalRequest,
    ) -> Result<Option<MemberPermit>, tokio::time::error::Elapsed> {
        let Some(gate) = self.admission.as_ref().filter(|gate| gate.member == member) else {
            return Ok(None);
        };
        let started = Instant::now();
        let class = match operation {
            "publish_connection" => WriteClass::Publication,
            "renew_batch" => WriteClass::RenewalBatch,
            _ => WriteClass::Maintenance,
        };
        let maintenance = !matches!(class, WriteClass::Publication);
        let ordered = gate.ordered.is_some();
        let mut timing = AdmissionTiming::start(
            member,
            operation,
            started,
            if ordered { eligible_until } else { deadline },
        );
        let mut permit = gate
            .acquire_request(deadline, eligible_until, class, renewal)
            .await;
        if let Ok(permit) = &mut permit {
            if let Some(timing) = &mut timing {
                let now = Instant::now();
                timing.acquired(now);
                if ordered {
                    timing.grant(now, deadline, maintenance);
                }
            }
            permit.1 = timing.take();
        }
        metrics::histogram!(
            "cma_member_write_admission_wait_seconds",
            "operation" => operation,
            "outcome" => if permit.is_ok() { "admitted" } else { "deadline" }
        )
        .record(started.elapsed().as_secs_f64());
        permit.map(Some)
    }
}

#[cfg(test)]
mod coalescing_tests;
#[cfg(test)]
mod tests;
