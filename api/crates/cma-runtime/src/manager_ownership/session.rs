use super::*;
use cma_runtime::observed_owner::{
    observed_owner_session_current, owner_session_needs_clock,
};

#[derive(Clone)]
pub(crate) struct OwnerSession {
    pub(super) gate: Arc<Gate>,
    pub(super) owner: Option<Owner>,
    pub(super) revision: u64,
}

impl OwnerSession {
    pub(crate) fn owner(&self) -> Option<TransportOwner> {
        match self.owner.as_ref() {
            Some(Owner::Agent(owner)) => Some(owner.clone()),
            _ => None,
        }
    }

    // formal: blocked — Acquire Tokio ownership locks and hold the effect guard around the checked current-session rule. | tokio::sync | observed_owner::observed_owner_session_current
    pub(crate) async fn permit(&self) -> Result<OwnershipPermit> {
        let effect = self.gate.effects.clone().read_owned().await;
        let state = self.gate.state.lock().await;
        if self.is_current(&state) {
            Ok(OwnershipPermit {
                _effect: effect,
                deadline: state.deadline,
            })
        } else {
            Err(refused())
        }
    }

    // formal: blocked — Acquire the Tokio gate mutex and map the checked current-session result into RuntimeError. | tokio::sync | observed_owner::observed_owner_session_current
    pub(crate) async fn check_current(&self) -> Result<()> {
        let state = self.gate.state.lock().await;
        if self.is_current(&state) {
            Ok(())
        } else {
            Err(refused())
        }
    }

    // formal: blocked — Sample a qualifying bound session's Tokio deadline. | tokio::time::Instant | observed_owner::owner_session_needs_clock, observed_owner::observed_owner_session_current
    fn is_current(&self, state: &GateState) -> bool {
        let current = state.record.owner.as_ref().map(Owner::observed);
        let session = self.owner.as_ref().map(Owner::observed);
        let remaining_ns = if owner_session_needs_clock(
            current, session, state.record.required, state.record.retired,
        ) {
            state.deadline.and_then(|deadline| {
                deadline.checked_duration_since(Instant::now()).map(|left| left.as_nanos())
            })
        } else {
            None
        };
        observed_owner_session_current(
            current, session, state.record.required, state.record.retired,
            state.record.revision, self.revision, remaining_ns,
        )
    }

    pub(crate) async fn expired(&self) {
        let mut changed = self.gate.changed.subscribe();
        loop {
            changed.borrow_and_update();
            let until = {
                let Ok(permit) = self.permit().await else {
                    return;
                };
                permit.deadline()
            };
            tokio::select! {
                result = changed.changed() => if result.is_err() { return },
                _ = async {
                    match until {
                        Some(until) => tokio::time::sleep_until(until).await,
                        None => std::future::pending().await,
                    }
                } => (),
            }
        }
    }
}
