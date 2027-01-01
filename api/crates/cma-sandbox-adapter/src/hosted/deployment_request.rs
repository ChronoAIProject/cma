//! Recover the exact historical provider request and construct the admitted successor.
use crate::provider_model::ProviderSandboxRequest;
use cma_runtime_wire::provider_finality::provider_request_digest;
use cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION;
use super::retained_deployment_policy::{historical_policy_order, retained_predecessor_selection, retained_successor_admission, retained_successor_fields, RetainedPredecessorFacts, RetainedPredecessorFacts::*, RetainedPredecessorPlan::*};
use super::deployment::{
    image_sha256, provider_request_fingerprint, provider_request_identity, validate_runtime_image,
    DeploymentError, RUNTIME_CONTRACT_METADATA, RUNTIME_GENERATION_METADATA,
    RUNTIME_IMAGE_METADATA, SPEC_FINGERPRINT_METADATA,
};

pub const JOURNAL_RECOVERY: &str = "CHRONO_RUNTIME_LEGACY_JOURNAL_RECOVERY_ENABLED";
const RUNTIME_GENERATION: &str = "CHRONO_RUNTIME_GENERATION";
const RUNTIME_CONTRACT: &str = "CHRONO_RUNTIME_CONTRACT";
const HISTORICAL_RUNTIME_CONTRACT: &str = "3";

// formal: core — Prefer the eligible current request and test each original historical policy in exact order, stopping at the first matching digest. | hosted::retained_deployment_policy::retained_predecessor_selection
pub fn retained_predecessor_for_digest(
        request: &ProviderSandboxRequest,
        recorded_contract: Option<&str>,
        digest: &str,
    ) -> Result<ProviderSandboxRequest, DeploymentError> {
        let identity = provider_request_identity(request)?;
        let decide = |facts: RetainedPredecessorFacts<'_>| retained_predecessor_selection(
            recorded_contract, &identity.runtime_contract, RUNTIME_CONTRACT_VERSION, digest, facts,
        );
        let initial = decide(Current(None));
        let route = if initial == ReadCurrentDigest {
            let actual_digest = provider_request_digest(request)?;
            decide(Current(Some(&actual_digest)))
        } else {
            initial
        };
        if route == ReturnCurrent {
            return Ok(request.clone());
        }

        if route == BeginHistory {
            let mut historical = request.clone();
            historical.metadata.insert(
                RUNTIME_CONTRACT_METADATA.into(),
                HISTORICAL_RUNTIME_CONTRACT.into(),
            );
            historical
                .env
                .insert(RUNTIME_CONTRACT.into(), HISTORICAL_RUNTIME_CONTRACT.into());
            for (index, policy) in historical_policy_order().into_iter().enumerate() {
                match policy {
                    Some(policy) => historical
                        .env
                        .insert(JOURNAL_RECOVERY.into(), policy.into()),
                    None => historical.env.remove(JOURNAL_RECOVERY),
                };
                historical.metadata.remove(SPEC_FINGERPRINT_METADATA);
                let fingerprint = provider_request_fingerprint(&historical)?;
                historical
                    .metadata
                    .insert(SPEC_FINGERPRINT_METADATA.into(), fingerprint);
                let observed = provider_request_digest(&historical)?;
                match decide(Historical { index, digest: &observed }) {
                    ReturnHistorical => return Ok(historical),
                    ContinueHistory => {},
                    Refuse => break,
                    _ => unreachable!("the historical digest has been observed"),
                }
            }
        }
        Err(DeploymentError::Rejected(
            "retained startup policy predecessor differs from its recorded request".into(),
        ))
    }

// formal: core — Correlate the exact Home, successor generation and frozen fingerprint before updating the original metadata and runtime environment. | hosted::retained_deployment_policy::retained_successor_admission
pub fn retained_startup_policy_successor(
        request: &ProviderSandboxRequest,
        image: &str,
        generation: u64,
    ) -> Result<ProviderSandboxRequest, DeploymentError> {
        validate_runtime_image(&request.image.uri)?;
        validate_runtime_image(image)?;
        use super::retained_deployment_policy::RetainedSuccessorPlan::*;
        let predecessor = provider_request_identity(request)?;
        let home = request.metadata.get("cma/home-identity").map(String::as_str);
        let environment_generation = request.env.get(RUNTIME_GENERATION).map(String::as_str);
        let metadata_generation = request.metadata.get(RUNTIME_GENERATION_METADATA).map(String::as_str);
        let decide = |observed: Option<&str>| retained_successor_admission(
            predecessor.generation, generation, request.volumes.len(), home,
            environment_generation, metadata_generation, &predecessor.spec_fingerprint, observed,
        );
        if decide(None) == RefuseGenerationOrHome {
            return Err(DeploymentError::Rejected(
                "retained startup policy requires an exact home and a reserved successor generation".into(),
            ));
        }
        let mut successor = request.clone();
        successor.metadata.remove(SPEC_FINGERPRINT_METADATA);
        let fingerprint = provider_request_fingerprint(&successor)?;
        if decide(Some(&fingerprint)) != Render {
            return Err(DeploymentError::Rejected(
                "frozen retained runtime fingerprint does not match".into(),
            ));
        }

        let generation = generation.to_string();
        let image_identity = image_sha256(image);
        let fields = retained_successor_fields(image, &image_identity, &generation, RUNTIME_CONTRACT_VERSION);
        successor.image.uri = fields.image_uri.to_owned();
        successor.metadata.insert(RUNTIME_GENERATION_METADATA.into(), fields.generation.to_owned());
        successor.metadata.insert(RUNTIME_IMAGE_METADATA.into(), fields.image_identity.to_owned());
        successor.metadata.insert(RUNTIME_CONTRACT_METADATA.into(), fields.contract.to_owned());
        let contract = fields.contract.to_owned();
        successor.env.insert(RUNTIME_GENERATION.into(), generation);
        successor.env.insert(RUNTIME_CONTRACT.into(), contract);
        successor.env.remove(JOURNAL_RECOVERY);
        successor.metadata.insert(
            SPEC_FINGERPRINT_METADATA.into(),
            provider_request_fingerprint(&successor)?,
        );
        Ok(successor)
    }


#[doc(hidden)]
#[macro_export]
macro_rules! hosted_deployment_request {
    () => {
use super::{
    HostedDeployment,
};
use crate::{
    provider::ProviderSandboxRequest, AdapterError, RuntimeProvisionRequest, SandboxSpec,
};
#[cfg(test)]
use crate::RUNTIME_CONTRACT_VERSION;
#[cfg(test)]
use super::deployment::{RUNTIME_CONTRACT_METADATA, SPEC_FINGERPRINT_METADATA, provider_request_fingerprint};
use std::borrow::Cow;

pub(crate) use cma_sandbox_adapter::hosted_deployment_request::JOURNAL_RECOVERY;
#[cfg(test)]
const RUNTIME_GENERATION: &str = "CHRONO_RUNTIME_GENERATION";
#[cfg(test)]
const RUNTIME_CONTRACT: &str = "CHRONO_RUNTIME_CONTRACT";

impl RuntimeProvisionRequest {
    // formal: core — Apply the original release only when the request has no recorded image. | hosted::retained_deployment_policy::released_image_to_apply
    pub(in crate::hosted) fn released_spec(&self) -> Cow<'_, SandboxSpec> {
        let image = cma_sandbox_adapter::retained_deployment_policy::released_image_to_apply(
            self.spec.runtime_image.as_deref(), self.released.as_ref().map(|released| released.agent.as_str()),
        );
        match image {
            Some(image) => {
                let mut spec = self.spec.clone();
                spec.runtime_image = Some(image.to_owned());
                Cow::Owned(spec)
            }
            None => Cow::Borrowed(&self.spec),
        }
    }
}

impl HostedDeployment {
    /// A recorded image wins over the release captured for new work.
    // formal: no decision — Render the original request and copy its exact optional allocation key into the provider metadata.
    pub fn render_request(
        &self,
        request: &RuntimeProvisionRequest,
    ) -> crate::Result<ProviderSandboxRequest> {
        let mut rendered = self.render_runtime(&request.released_spec(), request.generation)?;
        if let Some(key) = &request.native_allocation_key {
            rendered.metadata.insert(
                ProviderSandboxRequest::NATIVE_ALLOCATION_KEY.into(),
                key.clone(),
            );
        }
        Ok(rendered)
    }
}

pub(crate) trait RetainedPredecessor: Sized {
    fn retained_predecessor_for_digest(
        &self,
        recorded_contract: Option<&str>,
        digest: &str,
    ) -> crate::Result<Self>;
}

impl RetainedPredecessor for ProviderSandboxRequest {
    // formal: no decision — Forward the actual request to the lower deployment function and preserve its error conversion.
    fn retained_predecessor_for_digest(
        &self,
        recorded_contract: Option<&str>,
        digest: &str,
    ) -> crate::Result<Self> {
        cma_sandbox_adapter::hosted_deployment_request::retained_predecessor_for_digest(self, recorded_contract, digest).map_err(Into::into)
    }
}

pub trait RetainedStartupPolicyRequest: Sized {
    /// Render an admitted retained successor from the frozen predecessor.
    fn retained_startup_policy_successor(&self, image: &str, generation: u64) -> crate::Result<Self>;
}

impl RetainedStartupPolicyRequest for ProviderSandboxRequest {
    // formal: no decision — Forward the actual request to the lower deployment function and preserve its error conversion.
    fn retained_startup_policy_successor(&self, image: &str, generation: u64) -> crate::Result<Self> {
        cma_sandbox_adapter::hosted_deployment_request::retained_startup_policy_successor(self, image, generation).map_err(Into::into)
    }
}

// formal: core — Check the original retained journal flag against the actual Home mode and native authority before removing the old setting. | hosted::retained_deployment_policy::retained_journal_home_allowed
pub(super) fn apply_retained_journal_policy(
    spec: &crate::SandboxSpec,
    env: &mut std::collections::BTreeMap<String, String>,
) -> crate::Result<()> {
    use cma_sandbox_adapter::retained_deployment_policy::{retained_journal_home_allowed, JournalHomeMode};
    use cma_runtime_wire::home_volume::HomeVolumeMode;
    let home = spec.retained_journal_recovery.and_then(|_| spec.home_volume.as_ref()).map(|home| {
        let mode = match home.request.policy.mode {
            HomeVolumeMode::LegacySnapshot => JournalHomeMode::LegacySnapshot,
            HomeVolumeMode::NativeVctEmptyV1 => JournalHomeMode::NativeVctEmptyV1,
            HomeVolumeMode::NativeVctFullHomeV2 => JournalHomeMode::NativeVctFullHomeV2,
        };
        (mode, home.receipt.native_authority.is_some())
    });
    if !retained_journal_home_allowed(spec.retained_journal_recovery, home) {
        return Err(AdapterError::Rejected(
            "retained startup policy requires an original home attachment".into(),
        ));
    }
    env.remove(JOURNAL_RECOVERY);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{ProviderPersistentVolumeClaim, ProviderVolume};

    #[test]
    fn rendered_runtime_omits_retired_journal_recovery_setting() {
        let spec = SandboxSpec {
            sandbox_id: "sandbox-test".into(),
            runtime_image: Some(format!(
                "registry.example/runtime@sha256:{}",
                "a".repeat(64)
            )),
            ..SandboxSpec::default()
        };
        let mut predecessor = HostedDeployment::default().render(&spec).unwrap();
        assert!(!predecessor.env.contains_key(JOURNAL_RECOVERY));

        predecessor.volumes.push(ProviderVolume {
            name: "home".into(),
            pvc: ProviderPersistentVolumeClaim {
                claim_name: "home-one".into(),
                create_if_not_exists: false,
                delete_on_sandbox_termination: false,
            },
            mount_path: "/home/cma".into(),
            read_only: false,
            sub_path: Some("home".into()),
        });
        predecessor
            .metadata
            .insert("cma/home-identity".into(), "a".repeat(43));
        predecessor
            .metadata
            .insert(RUNTIME_CONTRACT_METADATA.into(), "3".into());
        predecessor.env.insert(RUNTIME_CONTRACT.into(), "3".into());

        let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        for policy in [None, Some(false), Some(true)] {
            let mut predecessor = predecessor.clone();
            if let Some(policy) = policy {
                predecessor
                    .env
                    .insert(JOURNAL_RECOVERY.into(), policy.to_string());
            }
            predecessor.metadata.remove(SPEC_FINGERPRINT_METADATA);
            let fingerprint = provider_request_fingerprint(&predecessor).unwrap();
            predecessor
                .metadata
                .insert(SPEC_FINGERPRINT_METADATA.into(), fingerprint);

            let digest = crate::provider_request_digest(&predecessor).unwrap();
            let mut current = predecessor.clone();
            current.metadata.insert(
                RUNTIME_CONTRACT_METADATA.into(),
                RUNTIME_CONTRACT_VERSION.into(),
            );
            current
                .env
                .insert(RUNTIME_CONTRACT.into(), RUNTIME_CONTRACT_VERSION.into());
            current.env.remove(JOURNAL_RECOVERY);
            assert_eq!(
                current
                    .retained_predecessor_for_digest(Some("3"), &digest)
                    .unwrap(),
                predecessor
            );
            assert_eq!(
                current
                    .retained_predecessor_for_digest(None, &digest)
                    .unwrap(),
                predecessor
            );
            assert!(current
                .retained_predecessor_for_digest(Some(RUNTIME_CONTRACT_VERSION), &digest)
                .is_err());
            current.env.insert("TERM".into(), "dumb".into());
            assert!(current
                .retained_predecessor_for_digest(None, &digest)
                .is_err());

            let successor = predecessor
                .retained_startup_policy_successor(&image, 2)
                .unwrap();
            let replay = predecessor
                .retained_startup_policy_successor(&image, 2)
                .unwrap();
            assert_eq!(successor, replay);
            assert!(!successor.env.contains_key(JOURNAL_RECOVERY));
            assert_eq!(successor.env[RUNTIME_GENERATION], "2");
            assert_eq!(successor.env[RUNTIME_CONTRACT], "4");
            assert_eq!(successor.metadata[RUNTIME_CONTRACT_METADATA], "4");
            assert_eq!(successor.volumes, predecessor.volumes);
            assert_eq!(successor.image.uri, image);
            assert_eq!(
                predecessor.env.get(JOURNAL_RECOVERY).cloned(),
                policy.map(|value| value.to_string())
            );

            predecessor.env.insert("TERM".into(), "dumb".into());
            assert!(predecessor
                .retained_startup_policy_successor(&image, 2)
                .is_err());
        }
    }
}
    };
}
