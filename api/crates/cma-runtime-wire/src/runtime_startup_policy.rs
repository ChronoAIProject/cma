pub const RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE: &str =
    "application/vnd.cma.runtime-startup-policy.v1+json";
mod status_bound;

pub use status_bound::MAX_RUNTIME_STARTUP_POLICY_STATUS_BYTES;

#[cfg(verus_keep_ghost)]
include!("runtime_startup_policy_spec.rs");

use crate::{AdapterError, Result, RuntimeStatus, RuntimeStatusRequest};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeStartupPolicyObservation {
    pub runtime: RuntimeStatus,
    pub legacy_journal_recovery_enabled: bool,
}

// Keep the retained status projection independent of other response variants.
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum LegacyRuntimeStatus {
    RuntimeStatus(RuntimeStatus),
}

impl RuntimeStartupPolicyObservation {
    /// Older Supervisors answer with ordinary status. Absence cannot prove that recovery is off.
    // formal: blocked — Read bounded policy evidence first and accept retained status only as evidence that policy is unknown. | Serde boundary | Serde identifies the two exact envelopes. Runtime status validation retains the original authority and refusal. | retained_startup_status_only_accepts_the_exact_legacy_envelope
    pub fn decode(bytes: &[u8], request: &RuntimeStatusRequest) -> Result<Option<Self>> {
        if status_bound::runtime_startup_status_size_valid(bytes.len()) {
            if let Ok(observation) = serde_json::from_slice::<Self>(bytes) {
                observation.runtime.validate_for(request)?;
                return Ok(Some(observation));
            }
            if let Ok(LegacyRuntimeStatus::RuntimeStatus(status)) = serde_json::from_slice(bytes) {
                status.validate_for(request)?;
                return Ok(None);
            }
        }
        Err(AdapterError::Rejected(
            "runtime startup policy observation is invalid".into(),
        ))
    }
}
