//! The retained local media start fence; scheduler residence is not fence time.
use super::{ExecutionError, Journal, Lease};
use crate::{
    ingress::routing_store::{AdmittedPlan, EventIdentity, StoredTarget},
    telemetry::routed_turn,
};
use cmaeg_execution::turns::sequencer::{Sequencer, Ticket};
use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};

pub(crate) struct StartFence {
    sequencer: Sequencer,
    admissions: Mutex<HashMap<String, Reservation>>,
    pub bound: Duration,
}
impl StartFence {
    pub fn new(bound: Duration) -> Self {
        Self {
            sequencer: Sequencer::default(),
            admissions: Mutex::default(),
            bound,
        }
    }
    pub fn take(&self, identity: &EventIdentity, target: &str) -> Option<Ticket> {
        let mut admissions = self.admissions.lock().unwrap();
        if admissions
            .get(target)
            .is_some_and(|entry| entry.identity == *identity)
        {
            admissions.remove(target).map(|entry| entry.ticket)
        } else {
            None
        }
    }
    pub fn enter(&self, plan: &AdmittedPlan, target: &StoredTarget) -> Ticket {
        let ticket = self
            .take(&plan.identity, &target.id)
            .unwrap_or_else(|| self.ticket(plan, target));
        if ticket.waits() {
            routed_turn::mark_fenced();
        }
        ticket
    }
    fn ticket(&self, plan: &AdmittedPlan, target: &StoredTarget) -> Ticket {
        self.sequencer.enter(
            (
                plan.identity.channel_id.clone(),
                target.launch.event.conversation_id.clone(),
            ),
            crate::turns::preparation::has_attachments(&plan.activity),
        )
    }
    pub(crate) fn reserve(self: &Arc<Self>, plan: &AdmittedPlan) -> AdmissionTickets {
        let mut admissions = self.admissions.lock().unwrap();
        admissions.retain(|_, entry| entry.expires > tokio::time::Instant::now());
        let mut ids = Vec::new();
        for target in &plan.targets {
            if let Some(entry) = admissions.get_mut(&target.id) {
                entry.users += 1;
            } else {
                let ticket = self.ticket(plan, target);
                if !ticket.waits() && !crate::turns::preparation::has_attachments(&plan.activity) {
                    continue;
                }
                admissions.insert(
                    target.id.clone(),
                    Reservation {
                        identity: plan.identity.clone(),
                        ticket,
                        users: 1,
                        generation: Arc::new(()),
                        committed: false,
                        expires: tokio::time::Instant::now() + self.bound,
                    },
                );
            }
            ids.push((target.id.clone(), admissions[&target.id].generation.clone()));
        }
        AdmissionTickets {
            fence: self.clone(),
            ids,
            committed: false,
        }
    }
}
struct Reservation {
    identity: EventIdentity,
    ticket: Ticket,
    users: usize,
    generation: Arc<()>,
    committed: bool,
    expires: tokio::time::Instant,
}
pub(crate) struct AdmissionTickets {
    fence: Arc<StartFence>,
    ids: Vec<(String, Arc<()>)>,
    committed: bool,
}
impl AdmissionTickets {
    pub(crate) fn commit(&mut self) {
        self.committed = true;
    }
}
impl Drop for AdmissionTickets {
    fn drop(&mut self) {
        let mut admissions = self.fence.admissions.lock().unwrap();
        for (id, generation) in &self.ids {
            if let Some(entry) = admissions
                .get_mut(id)
                .filter(|entry| Arc::ptr_eq(&entry.generation, generation))
            {
                entry.users -= 1;
                entry.committed |= self.committed;
                if entry.users == 0 && !entry.committed {
                    admissions.remove(id);
                }
            }
        }
    }
}

/// Called only after the preparation future has released its mutable lease borrow.
pub(super) async fn remaining(
    journal: &Journal,
    lease: &mut Lease,
    wait: impl Future<Output = bool>,
) -> Result<(), ExecutionError> {
    tokio::pin!(wait);
    let seconds = lease
        .state
        .event_expires_at
        .saturating_sub((journal.clock)());
    if seconds <= 0 {
        return Err(ExecutionError::Expired);
    }
    let expiry = tokio::time::sleep(Duration::from_secs(seconds as u64));
    tokio::pin!(expiry);
    loop {
        journal.renew(lease).await?;
        if lease.state.event_expires_at <= (journal.clock)() {
            return Err(ExecutionError::Expired);
        }
        tokio::select! {
            biased;
            () = &mut expiry => return Err(ExecutionError::Expired),
            _ = &mut wait => return journal.guard(lease).await,
            () = tokio::time::sleep(Duration::from_secs(10)) => {},
        }
    }
}
