use cma_runtime_wire::{
    runtime::RuntimeHandle,
    runtime_startup_policy::RuntimeStartupPolicyObservation,
    runtime_status::RuntimeStatusRequest,
};
use crate::{
    adapter::{RuntimeAdoptionRequest, RuntimeProvisionRequest, SandboxAdapterTypes},
    error::{AdapterError, Result},
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_startup_policy_spec.rs");

use serde::{Deserialize, Serialize};

pub(crate) mod image_matching;
use image_matching::image_bytes_match_at;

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
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedStartupPolicyExpectation {
    HistoricalJournal { enabled: bool },
    Contract4,
}

impl RetainedStartupPolicyExpectation {
    /// Compare the independently verified image contract and negotiated readback.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_readback_matches(self, observed_contract, observed_journal_recovery, result)))]
    pub fn matches(self, observed_contract: &str, observed_journal_recovery: bool) -> bool {
        match self {
            Self::HistoricalJournal { enabled } => enabled == observed_journal_recovery,
            Self::Contract4 => observed_contract == "4" && !observed_journal_recovery,
        }
    }
}

/// Exact running image and Supervisor state required by a retained transition.
pub struct RetainedStartupPolicyReadback<'a, Identity> {
    pub runtime: &'a Identity,
    pub boot_id: &'a str,
    pub image: &'a str,
    pub config_digest: &'a str,
    pub expectation: RetainedStartupPolicyExpectation,
}

/// Compare the manifest and config identities using their respective transport prefixes.
// Rule — Compare exact identities after removing at most one prefix from each observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == running_image_rule(running_image, manifest, config)))]
pub fn running_image_matches(running_image: &str, manifest: &str, config: &str) -> bool {
    let image = running_image.as_bytes();
    let manifest = manifest.as_bytes();
    let config = config.as_bytes();
    let manifest_prefix: &[u8] = b"docker-pullable://";
    let containerd_prefix: &[u8] = b"containerd://";
    let docker_prefix: &[u8] = b"docker://";

    let manifest_offset = if image_bytes_match_at(image, 0, manifest_prefix) {
        manifest_prefix.len()
    } else {
        0
    };
    let config_offset = if image_bytes_match_at(image, 0, containerd_prefix) {
        containerd_prefix.len()
    } else if image_bytes_match_at(image, 0, docker_prefix) {
        docker_prefix.len()
    } else {
        0
    };

    (image.len() - manifest_offset == manifest.len()
        && image_bytes_match_at(image, manifest_offset, manifest))
        || (image.len() - config_offset == config.len()
            && image_bytes_match_at(image, config_offset, config))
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

/// Inspect and replace one retained runtime under its admitted startup policy.
#[async_trait::async_trait]
pub trait RetainedStartupPolicyControl<F: SandboxAdapterTypes>: Send + Sync {
    async fn inspect_retained_startup_policy(
        &self,
        request: &RuntimeAdoptionRequest<F>,
    ) -> Result<RetainedStartupPolicyPredecessor>;

    async fn upgrade_retained_runtime_policy(
        &self,
        request: &RuntimeAdoptionRequest<F>,
        next: &RuntimeProvisionRequest<F>,
        admission: &RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<RuntimeHandle>;

    /// Apply the admitted image and generation to the exact stopped runtime.
    /// Success requires the provider to preserve the stopped state.
    // formal: no decision — Return the original fixed provider refusal.
    async fn park_retained_runtime_policy(
        &self,
        _request: &RuntimeAdoptionRequest<F>,
        _admission: &RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        Err(AdapterError::Unsupported(
            "park retained runtime startup policy".into(),
        ))
    }

    async fn verify_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &RetainedStartupPolicyReadback<'_, RuntimeStatusRequest>,
    ) -> Result<RuntimeStartupPolicyObservation>;
}
