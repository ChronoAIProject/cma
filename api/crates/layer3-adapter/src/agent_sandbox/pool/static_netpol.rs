//! Deployment-scoped static `NetworkPolicy` independent of `SandboxTemplate` lifetime.
//!
//! Warm Pool v2 decouples Pod network isolation from `SandboxTemplate`-managed policies so
//! retiring a superseded `SandboxTemplate` never removes network isolation for surviving or
//! revived (`Op 7 Revive`) Sandboxes.
use std::collections::BTreeMap;

use k8s_openapi::api::networking::v1::{NetworkPolicy, NetworkPolicySpec};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta};
use kube::ResourceExt;
use sha2::{Digest, Sha256};

use super::super::allocation_dispatch::send_once;
use super::reflector_cache::CachedStaticNetPol;
use super::v2_trace::{PoolReconcileTrace, ProviderWrite};
use super::{
    api_error, rejected, AgentSandboxConfig, AgentSandboxPools, NativePoolPodPolicy, Result,
    OWNER_LABEL,
};
use crate::agent_sandbox::NativeTemplateNetworkPolicy;
use crate::AdapterError;

/// Pod label selecting the deployment-scoped static `NetworkPolicy`.
pub use cma_sandbox_adapter::management_definition::STATIC_NETPOL_LABEL;
/// Annotation recording the full 64-hex isolation profile digest on the static `NetworkPolicy`.
pub const STATIC_NETPOL_DIGEST_ANNOTATION: &str = "cma/isolation-profile-sha256";

/// Receipt for an ensured deployment-scoped static `NetworkPolicy`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticNetworkPolicyReceipt {
    pub name: String,
    pub uid: String,
    pub resource_version: String,
    pub isolation_profile_sha256: String,
}

/// Canonical 64-character lowercase hex SHA-256 of a validated `NativeTemplateNetworkPolicy`.
pub fn isolation_profile_sha256(policy: &NativeTemplateNetworkPolicy) -> Result<String> {
    policy.isolation_profile_sha256()
}

/// Deterministic 64-character lowercase hex sentinel when no explicit `NetworkPolicy` is set.
pub fn unrestricted_isolation_profile_sha256() -> String {
    format!("{:x}", Sha256::digest(b"cma-static-netpol-v1:unrestricted"))
}

/// Deterministic Kubernetes `NetworkPolicy` resource name (`<= 63` DNS-1123 label characters).
pub fn static_network_policy_name(isolation_profile_sha256: &str) -> Result<String> {
    if !crate::provider_finality::digest(isolation_profile_sha256) {
        return Err(rejected("invalid isolation profile digest"));
    }
    Ok(format!("cma-netpol-{}", &isolation_profile_sha256[..48]))
}

pub(super) fn profile_label_value(isolation_profile_sha256: &str) -> Result<&str> {
    if !crate::provider_finality::digest(isolation_profile_sha256) {
        return Err(rejected("invalid isolation profile digest"));
    }
    Ok(&isolation_profile_sha256[..48])
}

pub(super) fn desired_static_network_policy(
    config: &AgentSandboxConfig,
    policy: &NativeTemplateNetworkPolicy,
) -> Result<NetworkPolicy> {
    config.validate()?;
    let sha = isolation_profile_sha256(policy)?;
    let label_value = profile_label_value(&sha)?.to_owned();
    let name = static_network_policy_name(&sha)?;
    Ok(NetworkPolicy {
        metadata: ObjectMeta {
            name: Some(name),
            namespace: Some(config.namespace.clone()),
            labels: Some(BTreeMap::from([
                (OWNER_LABEL.to_owned(), config.deployment.clone()),
                (STATIC_NETPOL_LABEL.to_owned(), label_value.clone()),
            ])),
            annotations: Some(BTreeMap::from([(
                STATIC_NETPOL_DIGEST_ANNOTATION.to_owned(),
                sha,
            )])),
            ..ObjectMeta::default()
        },
        spec: Some(NetworkPolicySpec {
            pod_selector: Some(LabelSelector {
                match_labels: Some(BTreeMap::from([(
                    STATIC_NETPOL_LABEL.to_owned(),
                    label_value,
                )])),
                match_expressions: None,
            }),
            policy_types: Some(vec!["Ingress".to_owned(), "Egress".to_owned()]),
            ingress: Some(policy.ingress().to_vec()),
            egress: Some(policy.egress().to_vec()),
        }),
    })
}

pub(super) fn verify_static_network_policy_obj(
    actual: &NetworkPolicy,
    desired: &NetworkPolicy,
) -> Result<()> {
    let expected_name = desired.metadata.name.as_deref().unwrap_or_default();
    let expected_ns = desired.metadata.namespace.as_deref();
    if actual.name_any() != expected_name
        || actual.namespace().as_deref() != expected_ns
        || actual.metadata.deletion_timestamp.is_some()
        || actual.uid().as_deref().is_none_or(str::is_empty)
        || actual
            .resource_version()
            .as_deref()
            .is_none_or(str::is_empty)
        || actual
            .metadata
            .owner_references
            .as_ref()
            .is_some_and(|owners| !owners.is_empty())
    {
        return Err(AdapterError::NativePoolConfigurationDrift);
    }
    if desired
        .labels()
        .iter()
        .any(|(k, v)| actual.labels().get(k) != Some(v))
        || desired
            .annotations()
            .iter()
            .any(|(k, v)| actual.annotations().get(k) != Some(v))
    {
        return Err(AdapterError::NativePoolConfigurationDrift);
    }
    let Some(actual_spec) = actual.spec.as_ref() else {
        return Err(AdapterError::NativePoolConfigurationDrift);
    };
    let Some(desired_spec) = desired.spec.as_ref() else {
        return Err(AdapterError::NativePoolConfigurationDrift);
    };
    let selector_matches = actual_spec.pod_selector == desired_spec.pod_selector;
    let types_match = actual_spec.policy_types == desired_spec.policy_types;
    let ingress_matches = actual_spec.ingress.as_deref().unwrap_or_default()
        == desired_spec.ingress.as_deref().unwrap_or_default();
    let egress_matches = actual_spec.egress.as_deref().unwrap_or_default()
        == desired_spec.egress.as_deref().unwrap_or_default();
    if !selector_matches || !types_match || !ingress_matches || !egress_matches {
        return Err(AdapterError::NativePoolConfigurationDrift);
    }
    Ok(())
}

pub(super) fn extract_cached_static_netpol(
    config: &AgentSandboxConfig,
    actual: &NetworkPolicy,
) -> Result<CachedStaticNetPol> {
    if actual.namespace().as_deref() != Some(&config.namespace)
        || actual.labels().get(OWNER_LABEL) != Some(&config.deployment)
        || actual
            .metadata
            .owner_references
            .as_ref()
            .is_some_and(|owners| !owners.is_empty())
    {
        return Err(AdapterError::NativePoolConfigurationDrift);
    }
    let uid = actual
        .uid()
        .filter(|v| !v.is_empty())
        .ok_or(AdapterError::NativePoolConfigurationDrift)?;
    let resource_version = actual
        .resource_version()
        .filter(|v| !v.is_empty())
        .ok_or(AdapterError::NativePoolConfigurationDrift)?;
    let sha = actual
        .annotations()
        .get(STATIC_NETPOL_DIGEST_ANNOTATION)
        .filter(|v| crate::provider_finality::digest(v))
        .cloned()
        .ok_or(AdapterError::NativePoolConfigurationDrift)?;
    let spec = actual
        .spec
        .as_ref()
        .ok_or(AdapterError::NativePoolConfigurationDrift)?;
    let policy = NativeTemplateNetworkPolicy::from_rules(
        spec.ingress.clone().unwrap_or_default(),
        spec.egress.clone().unwrap_or_default(),
    )?;
    if isolation_profile_sha256(&policy)? != sha {
        return Err(AdapterError::NativePoolConfigurationDrift);
    }
    let desired = desired_static_network_policy(config, &policy)?;
    let mut normalized = actual.clone();
    normalized.metadata.deletion_timestamp = None;
    verify_static_network_policy_obj(&normalized, &desired)?;
    Ok(CachedStaticNetPol {
        name: actual.name_any(),
        uid,
        resource_version,
        isolation_profile_sha256: sha,
        policy,
        deleting: actual.metadata.deletion_timestamp.is_some(),
    })
}

impl AgentSandboxPools {
    /// Idempotently ensure the deployment-scoped static `NetworkPolicy` exists and matches
    /// the desired rules. Uses 0 HTTP calls when `PoolReflectorCache` already holds an exact
    /// non-deleting match; on `409` or transport uncertainty performs an O(1) GET + verify.
    /// Each create it attempts is recorded in `trace` before it is sent, and
    /// stays unanswered there unless the provider answers that create itself.
    pub async fn ensure_static_network_policy(
        &self,
        policy: &NativeTemplateNetworkPolicy,
        trace: &mut PoolReconcileTrace,
    ) -> Result<StaticNetworkPolicyReceipt> {
        let desired = desired_static_network_policy(&self.config, policy)?;
        let sha = isolation_profile_sha256(policy)?;
        if let Some(cached) = self
            .reflector
            .as_ref()
            .and_then(|cache| cache.get_static_netpol(&sha))
        {
            if !cached.deleting && cached.policy == *policy {
                return Ok(StaticNetworkPolicyReceipt {
                    name: cached.name,
                    uid: cached.uid,
                    resource_version: cached.resource_version,
                    isolation_profile_sha256: cached.isolation_profile_sha256,
                });
            }
        }
        let name = desired.name_any();
        let actual = match self
            .network_policies
            .get_opt(&name)
            .await
            .map_err(api_error)?
        {
            Some(existing) => existing,
            None => {
                trace.create_sent(ProviderWrite::NetworkPolicyCreate);
                let created = send_once(&self.network_policies, &desired).await?;
                trace.create_answered(
                    ProviderWrite::NetworkPolicyCreate,
                    crate::agent_sandbox::create_outcome::outcome(
                        cma_sandbox_adapter::CreatePolicy::Pool,
                        &created,
                    ),
                );
                match created {
                    Ok(created) => created,
                    Err(error) => match self
                        .network_policies
                        .get_opt(&name)
                        .await
                        .map_err(api_error)?
                    {
                        Some(existing) => existing,
                        None => return Err(api_error(error)),
                    },
                }
            }
        };
        verify_static_network_policy_obj(&actual, &desired)?;
        Ok(StaticNetworkPolicyReceipt {
            name: actual.name_any(),
            uid: actual
                .uid()
                .ok_or_else(|| rejected("static NetworkPolicy UID missing"))?,
            resource_version: actual
                .resource_version()
                .ok_or_else(|| rejected("static NetworkPolicy resourceVersion missing"))?,
            isolation_profile_sha256: sha,
        })
    }

    /// Verify static `NetworkPolicy` availability for a pool/sandbox Pod policy WITHOUT
    /// reading `SandboxTemplate` or `SandboxWarmPool` (0-HTTP when reflector cache is warm,
    /// O(1) single-object GET fallback otherwise).
    pub(crate) async fn verify_static_network_policy(
        &self,
        pod_policy: &NativePoolPodPolicy,
    ) -> Result<()> {
        let Some(policy) = pod_policy.template_network_policy.as_ref() else {
            return Ok(());
        };
        let desired = desired_static_network_policy(&self.config, policy)?;
        let sha = isolation_profile_sha256(policy)?;
        if let Some(cache) = self.reflector.as_ref() {
            if let Some(cached) = cache.get_static_netpol(&sha) {
                if cached.deleting || cached.policy != *policy {
                    return Err(AdapterError::NativePoolConfigurationDrift);
                }
                return Ok(());
            }
        }
        let name = desired.name_any();
        let Some(actual) = self
            .network_policies
            .get_opt(&name)
            .await
            .map_err(api_error)?
        else {
            return Err(AdapterError::NativePoolDefinitionAbsent {
                pool: false,
                template: true,
            });
        };
        verify_static_network_policy_obj(&actual, &desired)
    }
}
