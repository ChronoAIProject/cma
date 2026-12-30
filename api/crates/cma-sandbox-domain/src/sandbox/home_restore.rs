//! Reader preparation for explicit home replacement. No restore admission or writer.
use super::SandboxModelError;
use crate::seconds_from_rfc3339;

pub use cma_sandbox_domain::home_restore_records::{
    SandboxHomeRestore, SandboxHomeRestoreAttestation, SandboxHomeRestoreEvidence,
    SandboxHomeRestoreEvidenceKind, SandboxHomeRestoreReceipt,
};
pub type SandboxSupersededHome = cma_sandbox_domain::home_restore_records::SandboxSupersededHome<
    layer3_adapter::agent_sandbox::NativePoolClaimRequest,
>;

impl super::Sandbox {
    pub(super) fn validate_home_restore(&self) -> Result<(), SandboxModelError> {
        let lifecycle = &self.lifecycle;
        if let Some(restore) = &lifecycle.home_restore {
            restore.validate()?;
        }
        let current = lifecycle.home.as_ref().and_then(|home| home.attachment());
        for (index, old) in lifecycle.superseded_homes.iter().enumerate() {
            old.home.validate(&self.id)?;
            let attachment = layer3_adapter::HomeVolumeAttachment {
                request: old.home.request.clone(),
                receipt: old.home.receipt.clone().ok_or_else(invalid)?,
            };
            if !identifier(&old.restore_id)
                || old.source_generation == 0
                || old.source_generation > lifecycle.runtime_generation_high_water
                || seconds_from_rfc3339(&old.superseded_at).is_none()
                || attachment.identity().map_err(|_| invalid())? != old.home_identity
                || current.as_ref().is_some_and(|home| {
                    home.request.scope == attachment.request.scope
                        && home.receipt.storage_reference == attachment.receipt.storage_reference
                        && home.receipt.storage_generation == attachment.receipt.storage_generation
                })
                || lifecycle.superseded_homes[..index]
                    .iter()
                    .any(|other| other.home_identity == old.home_identity)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }
}

use cma_sandbox_domain::home_restore_records::identifier;

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.home_restore")
}

#[cfg(test)]
#[path = "home_restore_tests.rs"]
mod tests;
