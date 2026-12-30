use super::{Sandbox, SandboxModelError};
use crate::retirement_archive_record::{
    invalid_retirement_archive as invalid, retirement_archive_preserved,
    retirement_archive_status_allowed,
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

    pub fn validate_retirement_archive(&self) -> Result<(), SandboxModelError> {
        if let Some(gate) = &self.lifecycle.retirement_archive {
            gate.validate()?;
            if !retirement_archive_status_allowed(self.status, Some(gate.verified.is_some())) {
                return Err(invalid());
            }
        }
        Ok(())
    }

    /// The supported coordinator writes its two transitions directly with a
    /// revision CAS and immutable evidence. Other persistence cannot clear,
    /// manufacture or replace a requirement/receipt, even when disabled.
    // formal: core — Require archive preservation before validating the successor record. | retirement_archive_record::retirement_archive_preserved
    pub fn validate_retirement_archive_successor(
        &self,
        next: &Self,
    ) -> Result<(), SandboxModelError> {
        if !retirement_archive_preserved(
            self.lifecycle.retirement_archive.as_ref(),
            next.lifecycle.retirement_archive.as_ref(),
        ) {
            return Err(invalid());
        }
        next.validate_retirement_archive()
    }
}
