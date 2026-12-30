//! Retained original home identity and the predecessor runtime generation.

use serde::{Deserialize, Serialize};

use super::{Sandbox, SandboxModelError};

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

impl SandboxHomeRecovery {
    pub fn validate_for(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        let attachment = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or_else(invalid)?;
        if self.home_identity != attachment.identity().map_err(|_| invalid())?
            || self.source_generation == 0
            || self.source_generation > sandbox.lifecycle.runtime_generation_high_water
            || self.resume_pause.as_ref().is_some_and(|pause| {
                pause.notice.as_ref().is_some_and(|notice| {
                    notice.trim().is_empty()
                        || notice.len() > 512
                        || notice.chars().any(char::is_control)
                })
            })
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.home_recovery")
}
