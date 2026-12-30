//! Retained original home identity and the predecessor runtime generation.

use serde::{Deserialize, Serialize};

use cma_runtime_wire::home_volume::HomeVolumeAuthority;
use cma_sandbox_contract::native_pool::CleanupRequest;

use crate::home::SandboxHome;
use crate::runtime_update_records::valid_version;
use crate::SandboxModelError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxHomeRecovery {
    pub home_identity: String,
    pub source_generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_pause: Option<SandboxRecoveryPause>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRecoveryPause {
    pub notice: Option<String>,
}

/// Original Home and generation observed from one Sandbox record.
pub trait HomeRecoverySource<Request> {
    fn retained_home(&self) -> Option<&SandboxHome<Request>>;
    fn generation_high_water(&self) -> u64;
}

impl SandboxHomeRecovery {
    // formal: open — Bind the provider-validated Home identity, generation bound and optional pause notice.
    pub fn validate_for<Request: HomeVolumeAuthority + CleanupRequest + Clone>(
        &self,
        sandbox: &impl HomeRecoverySource<Request>,
    ) -> Result<(), SandboxModelError> {
        let attachment = sandbox
            .retained_home()
            .and_then(|home| home.attachment())
            .ok_or_else(invalid)?;
        if self.home_identity != attachment.identity().map_err(|_| invalid())?
            || self.source_generation == 0
            || self.source_generation > sandbox.generation_high_water()
            || self
                .resume_pause
                .as_ref()
                .and_then(|pause| pause.notice.as_deref())
                .is_some_and(|notice| !valid_version(notice))
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.home_recovery")
}
