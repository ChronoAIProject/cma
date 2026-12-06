//! Schedule the local writes that contend on one Manager's member document.

use super::MongoAgentOwnership;
use crate::store::member_write_diagnostics::AdmissionTiming;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::time::{timeout_at, Instant};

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
}

impl MemberAdmission {
    pub(super) fn new(member: String) -> Self {
        Self {
            member,
            state: watch::channel(State::default()).0,
        }
    }

    async fn acquire(
        self: &Arc<Self>,
        deadline: Instant,
        maintenance: bool,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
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
        self.0.state.send_modify(|state| state.held = false);
    }
}

impl MongoAgentOwnership {
    pub(in crate::store) fn uses_member_admission(&self, member: &str) -> bool {
        self.admission
            .as_ref()
            .is_some_and(|gate| gate.member == member)
    }

    pub(in crate::store) async fn admit_member_write(
        &self,
        member: &str,
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Option<MemberPermit>, tokio::time::error::Elapsed> {
        let Some(gate) = self.admission.as_ref().filter(|gate| gate.member == member) else {
            return Ok(None);
        };
        let started = Instant::now();
        let mut timing = AdmissionTiming::start(member, operation, started, deadline);
        let maintenance = !matches!(
            operation,
            "publish_connection"
                | "acquire"
                | "startup_claim"
                | "startup_custody"
                | "startup_open_pin"
                | "startup_ready"
        ) && !super::super::agent_control_attempt::is_effect_operation(operation);
        let mut permit = gate.acquire(deadline, maintenance).await;
        if let Ok(permit) = &mut permit {
            if let Some(timing) = &mut timing {
                timing.acquired(Instant::now());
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
