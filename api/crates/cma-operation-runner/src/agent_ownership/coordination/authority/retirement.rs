use super::{Authority, ReceiverCancellation, Validity};
use crate::agent_ownership::coordination::{OwnershipError, RetirementIntent, Settlement};
use crate::agent_ownership::coordinator_rules::retirement_source;
use crate::ownership::{authority_retirement, AuthorityRetirement};
use std::sync::atomic::Ordering;
use tokio::time::Instant;

#[derive(Default)]
pub(in crate::agent_ownership::coordination) struct CleanupState {
    pub settlement: Option<Settlement>,
    pub legacy_forgotten: bool,
    pub local_quiescent: bool,
    pub observe_next: bool,
}

impl Authority {
    // formal: blocked — Cancel the receiver under the fixed cause of a direct request. | generic_revocation_and_deadline_equality_cannot_be_relabelled_as_containment
    pub(in crate::agent_ownership::coordination) fn cancel_receiver(&self) -> ReceiverCancellation {
        self.cancel_receiver_from("receiver_cancelled")
    }

    // formal: no decision — Revoke under the fixed cause of a direct request.
    pub fn revoke(&self) {
        self.revoke_for("explicit_revocation");
    }

    // formal: blocked — Sample the clock under the watch lock and apply the signal rule of the authority. | authority_expiry_at_the_cutoff_precedes_revocation_and_retirement
    pub(in crate::agent_ownership::coordination) fn revoke_for(&self, source: &'static str) {
        self.validity
            .send_modify(|state| state.revoke(Instant::now(), source));
    }

    // Read the winning transition. A later diagnostic or cleanup attempt
    // cannot change it, even if it reports a different receiver failure.
    // formal: core — Name what ended the retained state of the watch. | agent_ownership::coordinator_rules::retirement_source
    pub(in crate::agent_ownership::coordination) fn first_retirement_source(
        &self,
    ) -> Option<&'static str> {
        let state = *self.validity.borrow();
        retirement_source(state)
    }

    /// Fence the retained exact authority before detachment or any cleanup await.
    // formal: blocked — Observe the Tokio clock under the watch lock, apply the chosen retirement and publish its flag. | authority_expiry_at_the_cutoff_precedes_revocation_and_retirement
    pub fn begin_retirement(&self, intent: RetirementIntent) -> Result<(), OwnershipError> {
        let mut accepted = false;
        self.validity.send_modify(|state| {
            state.observe(Instant::now());
            match authority_retirement(state.retirement_state(), intent) {
                AuthorityRetirement::Start(intent) => {
                    *state = Validity::Retiring { intent };
                    accepted = true;
                }
                AuthorityRetirement::Continue => accepted = true,
                AuthorityRetirement::Refuse => (),
            }
        });
        if accepted {
            self.retiring.store(true, Ordering::Release);
            Ok(())
        } else {
            Err(OwnershipError::Stale)
        }
    }

    // formal: no decision — Read the retirement flag.
    pub fn is_retiring(&self) -> bool {
        self.retiring.load(Ordering::Acquire)
    }

    // formal: blocked — Observe and apply expiry through the Tokio watch before reading retained custody. | retry_retirement_requires_the_expired_owners_own_heartbeat
    pub fn retirement_pending(&self) -> bool {
        matches!(
            authority_retirement(self.observe_validity().retirement_state(), ()),
            AuthorityRetirement::Continue
        )
    }
}
