//! Retained original home identity and the predecessor runtime generation.

use cma_runtime_wire::home_volume::HomeVolumeAuthority;
use cma_sandbox_contract::native_pool::CleanupRequest;

use crate::home::SandboxHome;
use crate::home_recovery::home_recovery_valid;
use crate::SandboxModelError;

mod identity;
pub use identity::{SandboxHomeRecovery, SandboxRecoveryPause};

/// Original Home and generation observed from one Sandbox record.
pub trait HomeRecoverySource<Request> {
    fn retained_home(&self) -> Option<&SandboxHome<Request>>;
    fn generation_high_water(&self) -> u64;
}

impl SandboxHomeRecovery {
    // formal: core — Check the original attachment, source generation and retained pause notice. | home_recovery::home_recovery_valid
    pub fn validate_for<Request: HomeVolumeAuthority + CleanupRequest + Clone>(
        &self,
        sandbox: &impl HomeRecoverySource<Request>,
    ) -> Result<(), SandboxModelError> {
        let attached = sandbox
            .retained_home()
            .and_then(|home| home.attachment())
            .and_then(|attachment| attachment.identity().ok());
        let notice = self.resume_pause.as_ref().and_then(|pause| pause.notice.as_deref());
        if home_recovery_valid(
            self.home_identity.as_str(),
            attached.as_deref(),
            self.source_generation,
            sandbox.generation_high_water(),
            notice,
        ) {
            Ok(())
        } else {
            Err(invalid())
        }
    }
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.home_recovery")
}
