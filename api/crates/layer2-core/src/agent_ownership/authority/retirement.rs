use super::{Authority, ReceiverCancellation, Validity};
use crate::agent_ownership::{OwnershipError, RetirementIntent, Settlement};
use std::sync::atomic::Ordering;
use tokio::time::Instant;

#[derive(Default)]
pub(in crate::agent_ownership) struct CleanupState {
    pub settlement: Option<Settlement>,
    pub legacy_forgotten: bool,
    pub local_quiescent: bool,
    pub observe_next: bool,
}

impl Authority {
    pub(in crate::agent_ownership) fn cancel_receiver(&self) -> ReceiverCancellation {
        self.cancel_receiver_from("receiver_cancelled")
    }

    pub fn revoke(&self) {
        self.revoke_for("explicit_revocation");
    }

    pub(in crate::agent_ownership) fn revoke_for(&self, source: &'static str) {
        self.validity
            .send_modify(|state| state.revoke(Instant::now(), source));
    }

    // Read the winning transition. A later diagnostic or cleanup attempt
    // cannot change it, even if it reports a different receiver failure.
    pub(in crate::agent_ownership) fn first_retirement_source(&self) -> Option<&'static str> {
        match *self.validity.borrow() {
            Validity::Live { .. } => None,
            Validity::ReceiverCancelled { source, .. } | Validity::Revoked(source) => Some(source),
            Validity::Expired { .. } | Validity::RetryExpired { .. } => Some("lease_expired"),
            Validity::Retiring { intent } => Some(match intent {
                RetirementIntent::Inactive => "inactive",
                RetirementIntent::Cooperative => "cooperative",
            }),
            Validity::Unpublished => Some("unpublished"),
        }
    }

    /// Fence the retained exact authority before detachment or any cleanup await.
    pub fn begin_retirement(&self, intent: RetirementIntent) -> Result<(), OwnershipError> {
        let mut accepted = false;
        self.validity.send_modify(|state| {
            state.observe(Instant::now());
            match *state {
                Validity::Live { .. } => {
                    *state = Validity::Retiring { intent };
                    accepted = true;
                }
                Validity::Unpublished
                | Validity::Retiring { .. }
                | Validity::RetryExpired { .. }
                | Validity::ReceiverCancelled { .. } => accepted = true,
                _ => (),
            }
        });
        if accepted {
            self.retiring.store(true, Ordering::Release);
            Ok(())
        } else {
            Err(OwnershipError::Stale)
        }
    }

    pub fn is_retiring(&self) -> bool {
        self.retiring.load(Ordering::Acquire)
    }

    pub fn retirement_pending(&self) -> bool {
        matches!(
            self.observe_validity(),
            Validity::Unpublished
                | Validity::Retiring { .. }
                | Validity::RetryExpired { .. }
                | Validity::ReceiverCancelled { .. }
        )
    }
}
