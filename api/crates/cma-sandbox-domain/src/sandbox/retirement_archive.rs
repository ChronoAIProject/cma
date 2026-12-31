use super::{Sandbox, SandboxModelError};
use crate::retirement_archive_record::{
    invalid_retirement_archive as invalid, retirement_archive_save_allowed,
    retirement_archive_state_allowed,
};
pub use crate::retirement_archive_record::{
    RetirementArchiveReceipt, RetirementArchiveRequirement,
};
use crate::sandbox::ProviderRequest;

impl<Request: ProviderRequest> Sandbox<Request> {
    pub fn retirement_archive_pending(&self) -> bool {
        self.lifecycle
            .retirement_archive
            .as_ref()
            .is_some_and(|gate| gate.verified.is_none())
    }

    // formal: core — Validate the original archive against the current lifecycle status. | retirement_archive_record::retirement_archive_state_allowed
    pub fn validate_retirement_archive(&self) -> Result<(), SandboxModelError> {
        if !retirement_archive_state_allowed(self.lifecycle.retirement_archive.as_ref(), self.status) {
            return Err(invalid());
        }
        Ok(())
    }

    /// The supported coordinator writes its two transitions directly with a
    /// revision CAS and immutable evidence. Other persistence cannot clear,
    /// manufacture or replace a requirement/receipt, even when disabled.
    // formal: core — Pass both original archives and successor status to the checked guard. | retirement_archive_record::retirement_archive_save_allowed
    pub fn validate_retirement_archive_successor(
        &self,
        next: &Self,
    ) -> Result<(), SandboxModelError> {
        if !retirement_archive_save_allowed(
            self.lifecycle.retirement_archive.as_ref(),
            next.lifecycle.retirement_archive.as_ref(),
            next.status,
        ) {
            return Err(invalid());
        }
        Ok(())
    }
}
