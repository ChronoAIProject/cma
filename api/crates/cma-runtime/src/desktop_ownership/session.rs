use super::*;
use cma_runtime::desktop_custody::{
    desktop_session_step, DesktopSessionStep,
};
use cma_runtime::desktop_floor_observation::{
    desktop_control_event, desktop_owned_completion, DesktopControlEvent, DesktopControlStep,
};
use std::future::Future;

#[derive(Clone)]
pub(crate) struct Session {
    pub(super) receiver: Arc<DesktopReceiver>,
    pub(super) revision: u64,
    pub(super) owner: Option<DesktopOwnership>,
}

impl Session {
    // formal: core — Apply the checked session and current owner lease under the state guard. | desktop_custody::desktop_session_step
    fn deadline(&self) -> Result<Option<Instant>> {
        let state = self.receiver.state.lock().unwrap();
        match desktop_session_step(
            state.poisoned,
            state.revision,
            self.revision,
            state.legacy_closed,
            self.owner.as_ref(),
        ) {
            DesktopSessionStep::Legacy => Ok(None),
            DesktopSessionStep::CheckOwner(owner) if self.receiver.live(&state, owner) => {
                Ok(state.deadline)
            }
            DesktopSessionStep::CheckOwner(_) | DesktopSessionStep::Refuse => Err(refused()),
        }
    }

    /// Every frame read and send, including a blocked sink, goes through here.
    // formal: core — Apply the biased native event and recheck the lease before returning a value. | desktop_floor_observation::desktop_control_event
    pub(crate) async fn run<T>(&self, operation: impl Future<Output = T>) -> Result<T> {
        let mut changed = self.receiver.changed.subscribe();
        tokio::pin!(operation);
        loop {
            let deadline = self.deadline()?;
            let event = tokio::select! {
                biased;
                _ = async {
                    match deadline {
                        Some(until) => tokio::time::sleep_until(until).await,
                        None => std::future::pending().await,
                    }
                } => DesktopControlEvent::Deadline,
                _ = changed.changed() => DesktopControlEvent::StateChanged,
                result = &mut operation => DesktopControlEvent::Operation(result),
            };
            match desktop_control_event(event) {
                DesktopControlStep::Refuse => return Err(refused()),
                DesktopControlStep::ObserveAgain => {}
                DesktopControlStep::ConfirmAndReturn(result) => {
                    self.deadline()?;
                    return Ok(result);
                }
            }
        }
    }
}

pub(super) struct Finish(pub Session);

impl Drop for Finish {
    // formal: core — Retire only the completed owner's retained revision. | desktop_floor_observation::desktop_owned_completion
    fn drop(&mut self) {
        if self.0.owner.is_none() {
            return;
        }
        let receiver = &self.0.receiver;
        let mut state = receiver.state.lock().unwrap();
        if desktop_owned_completion(self.0.owner.as_ref(), self.0.revision, state.revision) {
            // No serial gate here: takeover/revoke may hold it while joining
            // this exact task. Persist the terminal floor under the state lock.
            let _ = receiver.retire(&mut state);
        }
    }
}
