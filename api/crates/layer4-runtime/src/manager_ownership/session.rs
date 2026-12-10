use super::*;

/// Process-local authority. The persisted record alone is only a high-water mark.
#[derive(Clone, Copy)]
pub(super) enum Confirmation {
    Closed,
    Sandbox,
    AgentUntil(Instant),
}

impl Confirmation {
    pub(super) fn is_live(self) -> bool {
        match self {
            Self::Closed => false,
            Self::Sandbox => true,
            Self::AgentUntil(until) => Instant::now() < until,
        }
    }

    pub(super) fn agent_deadline(self) -> Option<Instant> {
        match self {
            Self::AgentUntil(until) => Some(until),
            _ => None,
        }
    }
}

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

    pub(crate) async fn permit(&self) -> Result<OwnershipPermit> {
        let effect = self.gate.effects.clone().read_owned().await;
        let state = self.gate.state.lock().await;
        if self.is_current(&state) {
            Ok(OwnershipPermit {
                _effect: effect,
                deadline: state.confirmation.agent_deadline(),
            })
        } else {
            Err(refused())
        }
    }

    pub(crate) async fn check_current(&self) -> Result<()> {
        let state = self.gate.state.lock().await;
        if self.is_current(&state) {
            Ok(())
        } else {
            Err(refused())
        }
    }

    fn is_current(&self, state: &GateState) -> bool {
        match &self.owner {
            None => !state.record.required && state.record.revision == self.revision,
            Some(owner) => {
                state.record.required
                    && !state.record.retired
                    && state.record.owner.as_ref() == Some(owner)
                    && state.confirmation.is_live()
            }
        }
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
