use super::deployment_bridge::HostedDeployment;
#[cfg(test)]
use super::deployment_bridge::{
    provider_request_fingerprint, RUNTIME_CONTRACT_METADATA, SPEC_FINGERPRINT_METADATA,
};
use crate::{provider::ProviderSandboxRequest, AdapterError, RuntimeProvisionRequest, SandboxSpec};
#[cfg(test)]
use cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION;
use std::borrow::Cow;

pub use super::deployment_request::JOURNAL_RECOVERY;
#[cfg(test)]
const RUNTIME_GENERATION: &str = "CHRONO_RUNTIME_GENERATION";
#[cfg(test)]
const RUNTIME_CONTRACT: &str = "CHRONO_RUNTIME_CONTRACT";

// formal: core — Apply the original release only when the request has no recorded image. | hosted::retained_deployment_policy::released_image_to_apply
pub fn released_spec(request: &RuntimeProvisionRequest) -> Cow<'_, SandboxSpec> {
    let image = crate::retained_deployment_policy::released_image_to_apply(
        request.spec.runtime_image.as_deref(),
        request
            .released
            .as_ref()
            .map(|released| released.agent.as_str()),
    );
    match image {
        Some(image) => {
            let mut spec = request.spec.clone();
            spec.runtime_image = Some(image.to_owned());
            Cow::Owned(spec)
        }
        None => Cow::Borrowed(&request.spec),
    }
}

impl HostedDeployment {
    /// A recorded image wins over the release captured for new work.
    // formal: no decision — Render the original request and copy its exact optional allocation key into the provider metadata.
    pub fn render_request(
        &self,
        request: &RuntimeProvisionRequest,
    ) -> crate::Result<ProviderSandboxRequest> {
        let mut rendered = self.render_runtime(&released_spec(request), request.generation)?;
        if let Some(key) = &request.native_allocation_key {
            rendered.metadata.insert(
                ProviderSandboxRequest::NATIVE_ALLOCATION_KEY.into(),
                key.clone(),
            );
        }
        Ok(rendered)
    }
}

pub trait RetainedPredecessor: Sized {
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
        super::deployment_request::retained_predecessor_for_digest(self, recorded_contract, digest)
            .map_err(Into::into)
    }
}

pub trait RetainedStartupPolicyRequest: Sized {
    /// Render an admitted retained successor from the frozen predecessor.
    fn retained_startup_policy_successor(
        &self,
        image: &str,
        generation: u64,
    ) -> crate::Result<Self>;
}

impl RetainedStartupPolicyRequest for ProviderSandboxRequest {
    // formal: no decision — Forward the actual request to the lower deployment function and preserve its error conversion.
    fn retained_startup_policy_successor(
        &self,
        image: &str,
        generation: u64,
    ) -> crate::Result<Self> {
        super::deployment_request::retained_startup_policy_successor(self, image, generation)
            .map_err(Into::into)
    }
}

// formal: core — Check the original retained journal flag against the actual Home mode and native authority before removing the old setting. | hosted::retained_deployment_policy::retained_journal_home_allowed
pub(crate) fn apply_retained_journal_policy(
    spec: &crate::SandboxSpec,
    env: &mut std::collections::BTreeMap<String, String>,
) -> crate::Result<()> {
    use crate::retained_deployment_policy::{retained_journal_home_allowed, JournalHomeMode};
    use cma_runtime_wire::home_volume::HomeVolumeMode;
    let home = spec
        .retained_journal_recovery
        .and_then(|_| spec.home_volume.as_ref())
        .map(|home| {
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
