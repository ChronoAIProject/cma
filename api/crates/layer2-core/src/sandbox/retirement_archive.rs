use super::{Sandbox, SandboxModelError, SandboxStatus};
pub use super::retirement_archive_record::{RetirementArchiveReceipt, RetirementArchiveRequirement};
use super::retirement_archive_record::invalid;

impl Sandbox {
    pub fn retirement_archive_pending(&self) -> bool {
        self.lifecycle
            .retirement_archive
            .as_ref()
            .is_some_and(|gate| gate.verified.is_none())
    }

    pub fn validate_retirement_archive(&self) -> Result<(), SandboxModelError> {
        if let Some(gate) = &self.lifecycle.retirement_archive {
            gate.validate()?;
            if !matches!(
                self.status,
                SandboxStatus::Retiring | SandboxStatus::Retired
            ) || (self.status == SandboxStatus::Retired && gate.verified.is_none())
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    /// The supported coordinator writes its two transitions directly with a
    /// revision CAS and immutable evidence. Other persistence cannot clear,
    /// manufacture or replace a requirement/receipt, even when disabled.
    pub fn validate_retirement_archive_successor(
        &self,
        next: &Self,
    ) -> Result<(), SandboxModelError> {
        if self.lifecycle.retirement_archive != next.lifecycle.retirement_archive
            || self.retirement_archive_pending()
        {
            return Err(invalid());
        }
        next.validate_retirement_archive()
    }
}

#[cfg(test)]
#[path = "retirement_archive_tests.rs"]
mod tests;
