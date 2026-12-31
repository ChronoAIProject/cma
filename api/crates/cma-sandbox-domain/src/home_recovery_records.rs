//! Retained original home identity and the predecessor runtime generation.

use cma_runtime_wire::home_volume::HomeVolumeAuthority;
use cma_sandbox_contract::native_pool::CleanupRequest;

use crate::home::SandboxHome;
use crate::SandboxModelError;

mod identity;
pub use identity::{SandboxHomeRecovery, SandboxRecoveryPause};

/// Original Home and generation observed from one Sandbox record.
pub trait HomeRecoverySource<Request> {
    fn retained_home(&self) -> Option<&SandboxHome<Request>>;
    fn generation_high_water(&self) -> u64;
}

impl SandboxHomeRecovery {
    // formal: core — Read the generation only after the provider reports the recorded Home identity and the source generation is positive. | home_recovery_records::identity::SandboxHomeRecovery::position_is_valid
    pub fn validate_for<Request: HomeVolumeAuthority + CleanupRequest + Clone>(
        &self,
        sandbox: &impl HomeRecoverySource<Request>,
    ) -> Result<(), SandboxModelError> {
        let attachment = sandbox
            .retained_home()
            .and_then(|home| home.attachment())
            .ok_or_else(invalid)?;
        let observed_identity = attachment.identity().map_err(|_| invalid())?;
        if !self.source_matches(observed_identity.as_str())
            || !self.position_is_valid(sandbox.generation_high_water())
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.home_recovery")
}
