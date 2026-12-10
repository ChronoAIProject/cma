//! Read back the effective startup policy from an identified Supervisor process.

use crate::{
    wire::ResponseFrame, AdapterError, Result, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeProvisionRequest, RuntimeStatus, RuntimeStatusRequest,
};
use serde::{Deserialize, Serialize};

pub const RUNTIME_STARTUP_POLICY_STATUS_MEDIA_TYPE: &str =
    "application/vnd.cma.runtime-startup-policy.v1+json";
pub(crate) const MAX_RUNTIME_STARTUP_POLICY_STATUS_BYTES: usize = 32_768;

/// Provider evidence to freeze with a retained transition's domain admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetainedStartupPolicyPredecessor {
    pub uid: String,
    pub resource_version: String,
    pub request_sha256: String,
    pub home_identity: String,
    pub image: String,
    pub generation: u64,
    pub journal_recovery: bool,
}

/// Exact intent frozen by the retained-home admission transaction.
pub struct RetainedStartupPolicyUpgrade<'a> {
    pub operation_id: &'a str,
    pub predecessor: &'a RetainedStartupPolicyPredecessor,
    pub target_image: &'a str,
    pub successor_generation: u64,
    pub journal_recovery: bool,
}

/// Startup proof selected by the admission that pinned the running image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedStartupPolicyExpectation {
    HistoricalJournal { enabled: bool },
    Contract4,
}

impl RetainedStartupPolicyExpectation {
    /// Compare the independently verified image contract and negotiated readback.
    pub fn matches(self, observed_contract: &str, observed_journal_recovery: bool) -> bool {
        match self {
            Self::HistoricalJournal { enabled } => enabled == observed_journal_recovery,
            Self::Contract4 => observed_contract == "4" && !observed_journal_recovery,
        }
    }
}

/// Exact running image and Supervisor state required by a retained transition.
pub struct RetainedStartupPolicyReadback<'a> {
    pub runtime: &'a RuntimeStatusRequest,
    pub boot_id: &'a str,
    pub image: &'a str,
    pub config_digest: &'a str,
    pub expectation: RetainedStartupPolicyExpectation,
}

#[cfg(test)]
mod tests {
    use super::RetainedStartupPolicyExpectation as Expectation;

    #[test]
    fn admitted_contract4_refuses_a_legacy_receiver_with_recovery_disabled() {
        assert!(Expectation::Contract4.matches("4", false));
        assert!(!Expectation::Contract4.matches("3", false));
        assert!(!Expectation::Contract4.matches("4", true));
    }

    #[test]
    fn historical_readback_requires_the_exact_admitted_boolean() {
        for enabled in [false, true] {
            let requirement = Expectation::HistoricalJournal { enabled };
            assert!(requirement.matches("3", enabled));
            assert!(!requirement.matches("3", !enabled));
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeStartupPolicyObservation {
    pub runtime: RuntimeStatus,
    pub legacy_journal_recovery_enabled: bool,
}

impl RuntimeStartupPolicyObservation {
    /// Older Supervisors answer with ordinary status. Absence cannot prove that recovery is off.
    pub fn decode(bytes: &[u8], request: &RuntimeStatusRequest) -> Result<Option<Self>> {
        if bytes.len() <= MAX_RUNTIME_STARTUP_POLICY_STATUS_BYTES {
            if let Ok(observation) = serde_json::from_slice::<Self>(bytes) {
                observation.runtime.validate_for(request)?;
                return Ok(Some(observation));
            }
            if let Ok(ResponseFrame::RuntimeStatus(status)) = serde_json::from_slice(bytes) {
                status.validate_for(request)?;
                return Ok(None);
            }
        }
        Err(AdapterError::Rejected(
            "runtime startup policy observation is invalid".into(),
        ))
    }
}

pub(crate) fn running_image_matches(running_image: &str, manifest: &str, config: &str) -> bool {
    let observed_manifest = running_image
        .strip_prefix("docker-pullable://")
        .unwrap_or(running_image);
    let observed_config = running_image
        .strip_prefix("containerd://")
        .or_else(|| running_image.strip_prefix("docker://"))
        .unwrap_or(running_image);
    observed_manifest == manifest || observed_config == config
}

/// Inspect and replace one retained runtime under its admitted startup policy.
#[async_trait::async_trait]
pub trait RetainedStartupPolicyControl: Send + Sync {
    async fn inspect_retained_startup_policy(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<RetainedStartupPolicyPredecessor>;

    async fn upgrade_retained_runtime_policy(
        &self,
        request: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
        admission: &RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<RuntimeHandle>;

    /// Apply the admitted image and generation to the exact stopped runtime.
    /// Success requires the provider to preserve the stopped state.
    async fn park_retained_runtime_policy(
        &self,
        _request: &RuntimeAdoptionRequest,
        _admission: &RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        Err(AdapterError::Unsupported(
            "park retained runtime startup policy".into(),
        ))
    }

    async fn verify_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &crate::RetainedStartupPolicyReadback<'_>,
    ) -> Result<RuntimeStartupPolicyObservation>;
}
