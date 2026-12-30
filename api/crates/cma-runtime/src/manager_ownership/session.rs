use super::*;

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

    // formal: blocked — Hold the ownership effect lock while evaluating the session. | ownership_session_contract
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

    // formal: blocked — Read the current session under the gate lock. | ownership_session_contract
    pub(crate) async fn check_current(&self) -> Result<()> {
        let state = self.gate.state.lock().await;
        if self.is_current(&state) {
            Ok(())
        } else {
            Err(refused())
        }
    }

    // formal: blocked — Read the monotonic lease and compare the retained wire owner. | ownership_session_contract
    fn is_current(&self, state: &GateState) -> bool {
        let bound = self.owner.is_some();
        let exact_owner = bound && state.record.owner == self.owner;
        let live = bound
            && state.record.required
            && !state.record.retired
            && exact_owner
            && state
                .deadline
                .is_some_and(|deadline| deadline > Instant::now());
        cma_runtime::enforcement::ownership_session_current(
            bound,
            state.record.required,
            state.record.revision == self.revision,
            state.record.retired,
            exact_owner,
            live,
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
