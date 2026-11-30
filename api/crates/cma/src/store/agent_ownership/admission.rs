//! Schedule the local writes that contend on one Manager's member document.

use super::MongoAgentOwnership;
use crate::store::member_write_diagnostics::AdmissionTiming;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use tokio::sync::watch;
use tokio::time::{sleep_until, timeout_at, Instant};

tokio::task_local! {
    /// The original work claim's cutoff, captured by the background publisher.
    pub(crate) static PUBLISH_CONNECTION_DEADLINE: Instant;
}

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

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum QueueKey {
    Maintenance(Instant, u64),
    Publication(u64),
}

#[derive(Default)]
struct DeadlineQueue {
    held: bool,
    sequence: u64,
    waiters: BTreeMap<QueueKey, Instant>,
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

    async fn acquire(
        self: &Arc<Self>,
        deadline: Instant,
        maintenance: bool,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        self.acquire_before(deadline, deadline, maintenance).await
    }

    async fn acquire_before(
        self: &Arc<Self>,
        deadline: Instant,
        eligible_until: Instant,
        maintenance: bool,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        if let Some(queue) = &self.ordered {
            return self
                .acquire_ordered(queue, deadline, eligible_until, maintenance)
                .await;
        }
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
                    return MemberPermit(self.clone(), None);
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
        maintenance: bool,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        let mut changes = self.state.subscribe();
        timeout_at(eligible_until, async {
            let (key, changed) = {
                let mut queue = queue.lock().unwrap();
                let key = if maintenance {
                    QueueKey::Maintenance(deadline, queue.sequence)
                } else {
                    QueueKey::Publication(queue.sequence)
                };
                queue.sequence += 1;
                queue.waiters.insert(key, eligible_until);
                (
                    key,
                    !queue.held
                        && queue
                            .waiters
                            .first_key_value()
                            .is_some_and(|(&first, _)| first == key),
                )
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
                        while queue
                            .waiters
                            .first_key_value()
                            .is_some_and(|(_, until)| *until <= now)
                        {
                            queue.waiters.pop_first();
                        }
                        if let Some((&first, &until)) = queue.waiters.first_key_value() {
                            if first == key {
                                queue.waiters.remove(&key);
                                queue.held = true;
                                return MemberPermit(self.clone(), None);
                            }
                            // A selected task can remain alive without ever being
                            // polled. Its eligibility timer lets the next waiter
                            // reclaim the turn without that task's cooperation.
                            until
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
            let was_first = queue
                .waiters
                .first_key_value()
                .is_some_and(|(&first, _)| first == self.key);
            queue.waiters.remove(&self.key);
            was_first && !queue.held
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

pub(in crate::store) struct MemberPermit(Arc<MemberAdmission>, Option<AdmissionTiming>);

impl MemberPermit {
    pub(in crate::store) fn diagnostic_id(&self) -> Option<u64> {
        self.1.as_ref().map(|timing| timing.id)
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
        let Some(gate) = self.admission.as_ref().filter(|gate| gate.member == member) else {
            return Ok(None);
        };
        let started = Instant::now();
        let maintenance = operation != "publish_connection";
        let ordered = gate.ordered.is_some();
        let mut timing = AdmissionTiming::start(
            member,
            operation,
            started,
            if ordered { eligible_until } else { deadline },
        );
        let mut permit = if ordered {
            gate.acquire_before(deadline, eligible_until, maintenance)
                .await
        } else {
            gate.acquire(deadline, maintenance).await
        };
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
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn ordered_maintenance_uses_cutoff_then_arrival_order() {
        let member = Arc::new(MemberAdmission::with_deadline_ordering(
            "member".into(),
            true,
        ));
        let soon = Instant::now() + Duration::from_secs(1);
        let later = soon + Duration::from_secs(1);
        let held = member.acquire(later, false).await.unwrap();
        let publication = member.acquire(soon, false);
        let later_cutoff = member.acquire(later, true);
        let earlier_cutoff = member.acquire(soon, true);
        let same_cutoff = member.acquire(soon, true);
        tokio::pin!(publication, later_cutoff, earlier_cutoff, same_cutoff);
        assert!(futures_util::poll!(&mut publication).is_pending());
        assert!(futures_util::poll!(&mut later_cutoff).is_pending());
        assert!(futures_util::poll!(&mut earlier_cutoff).is_pending());
        assert!(futures_util::poll!(&mut same_cutoff).is_pending());
        drop(held);
        assert!(futures_util::poll!(&mut same_cutoff).is_pending());
        assert!(futures_util::poll!(&mut later_cutoff).is_pending());
        assert!(futures_util::poll!(&mut publication).is_pending());
        drop(earlier_cutoff.await.unwrap());
        drop(same_cutoff.await.unwrap());
        drop(later_cutoff.await.unwrap());
        assert!(publication.await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn an_unpolled_selected_waiter_cannot_keep_an_expired_turn() {
        let member = Arc::new(MemberAdmission::with_deadline_ordering(
            "member".into(),
            true,
        ));
        let soon = Instant::now() + Duration::from_millis(100);
        let later = soon + Duration::from_secs(1);
        let held = member.acquire(later, false).await.unwrap();
        let mut selected = Box::pin(member.acquire(soon, true));
        assert!(futures_util::poll!(&mut selected).is_pending());
        let survivor = member.clone();
        let mut other = tokio::spawn(async move { survivor.acquire(later, true).await.unwrap() });
        tokio::task::yield_now().await;
        drop(held);
        assert!(futures_util::poll!(&mut other).is_pending());
        tokio::time::advance(Duration::from_millis(101)).await;
        let permit = other.await.unwrap();
        assert!(Instant::now() < later);
        assert!(selected.await.is_err());
        let next = member.acquire(later, true);
        tokio::pin!(next);
        assert!(futures_util::poll!(&mut next).is_pending());
        drop(permit);
        assert!(next.await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn maintenance_gets_the_first_turn_and_other_members_progress() {
        let member = Arc::new(MemberAdmission::new("member-a".into()));
        let other = Arc::new(MemberAdmission::new("member-b".into()));
        let deadline = Instant::now() + Duration::from_secs(2);
        let held = member.acquire(deadline, false).await.unwrap();
        let low = member.acquire(deadline, false);
        let high = member.acquire(deadline, true);
        tokio::pin!(low, high);
        assert!(futures_util::poll!(&mut low).is_pending());
        assert!(futures_util::poll!(&mut high).is_pending());
        let _other = other.acquire(deadline, false).await.unwrap();
        drop(held);
        assert!(futures_util::poll!(&mut low).is_pending());
        let priority = high.await.unwrap();
        assert!(futures_util::poll!(&mut low).is_pending());
        drop(priority);
        assert!(low.await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn dropped_and_expired_maintenance_waiters_release_priority() {
        let member = Arc::new(MemberAdmission::new("member".into()));
        let deadline = Instant::now() + Duration::from_secs(2);
        let held = member.acquire(deadline, false).await.unwrap();
        let mut cancelled = Box::pin(member.acquire(deadline, true));
        assert!(futures_util::poll!(&mut cancelled).is_pending());
        drop(cancelled);
        assert!(member
            .acquire(Instant::now() + Duration::from_millis(1), true)
            .await
            .is_err());
        drop(held);
        assert!(member.acquire(deadline, false).await.is_ok());
        assert!(member.acquire(Instant::now(), true).await.is_err());
    }
}
