//! Deployment-scoped static `NetworkPolicy` independent of `SandboxTemplate` lifetime.
//!
//! Warm Pool v2 decouples Pod network isolation from `SandboxTemplate`-managed policies so
//! retiring a superseded `SandboxTemplate` never removes network isolation for surviving or
//! revived (`Op 7 Revive`) Sandboxes.
use k8s_openapi::api::networking::v1::NetworkPolicy;
use kube::ResourceExt;

use super::reflector_cache::CachedStaticNetPol;
use super::v2_trace::PoolReconcileTrace;
use super::{
    api_error, rejected, AgentSandboxConfig, AgentSandboxPools, NativePoolPodPolicy, Result,
};
use crate::agent_sandbox::NativeTemplateNetworkPolicy;
use crate::AdapterError;
use cma_sandbox_adapter::native_static_network_policy::{
    cached_static_policy_rules_match, desired_static_policy, ensure_named_static_policy,
    extract_static_policy, get_named_static_policy, static_network_policy_matches,
    static_policy_receipt, StaticPolicyProviderError,
};
pub use cma_sandbox_adapter::native_static_network_policy::{
    unrestricted_isolation_profile_sha256, StaticNetworkPolicyReceipt,
    STATIC_NETPOL_DIGEST_ANNOTATION, STATIC_NETPOL_LABEL,
};

/// Canonical 64-character lowercase hex SHA-256 of a validated `NativeTemplateNetworkPolicy`.
// formal: blocked — Use the original Layer 3 digest of the typed provider policy. | Layer 3 policy codec and digest | Preserve the typed normalization and canonical encoded bytes. | static_netpol_tests::static_netpol_digests_and_names_are_deterministic_and_dns_safe
pub fn isolation_profile_sha256(policy: &NativeTemplateNetworkPolicy) -> Result<String> {
    policy.isolation_profile_sha256().map_err(Into::into)
}

/// Deterministic Kubernetes `NetworkPolicy` resource name (`<= 63` DNS-1123 label characters).
// formal: blocked — Map the checked isolation digest name into the existing Layer 3 result. | Wire digest and native policy name | Retain the exact digest error and returned DNS name. | static_netpol_tests::static_netpol_digests_and_names_are_deterministic_and_dns_safe
pub fn static_network_policy_name(isolation_profile_sha256: &str) -> Result<String> {
    cma_sandbox_adapter::native_static_network_policy::static_network_policy_name(
        isolation_profile_sha256,
    )
    .ok_or_else(|| rejected("invalid isolation profile digest"))
}

// formal: blocked — Forward the original digest to the native policy label builder. | Wire digest and string slicing | Carry the exact prefix after the same full digest validation. | static_netpol_tests::static_netpol_digests_and_names_are_deterministic_and_dns_safe
pub(super) fn profile_label_value(isolation_profile_sha256: &str) -> Result<&str> {
    cma_sandbox_adapter::native_static_network_policy::profile_label_value(isolation_profile_sha256)
        .ok_or_else(|| rejected("invalid isolation profile digest"))
}

// formal: blocked — Validate the original scope and typed policy before constructing the named object. | Layer 3 configuration and typed policy digest | Preserve configuration validation, then existing digest, and carry ordered ingress and egress slices unchanged. | static_netpol_tests::ensure_static_network_policy_is_idempotent_has_no_owner_refs_and_rejects_drift
pub(super) fn desired_static_network_policy(
    config: &AgentSandboxConfig,
    policy: &NativeTemplateNetworkPolicy,
) -> Result<NetworkPolicy> {
    config.validate()?;
    let sha = isolation_profile_sha256(policy)?;
    desired_static_policy(
        &config.namespace,
        &config.deployment,
        &sha,
        policy.ingress(),
        policy.egress(),
    )
    .ok_or_else(|| rejected("invalid isolation profile digest"))
}

// formal: blocked — Match the observed provider policy and preserve the typed Layer 3 drift error. | Kubernetes typed NetworkPolicy | Compare the original observed and requested metadata and normalized ingress and egress and keep the caller’s exact error. | static_netpol_tests::ensure_static_network_policy_is_idempotent_has_no_owner_refs_and_rejects_drift
pub(super) fn verify_static_network_policy_obj(
    actual: &NetworkPolicy,
    desired: &NetworkPolicy,
) -> Result<()> {
    if static_network_policy_matches(actual, desired) {
        Ok(())
    } else {
        Err(AdapterError::NativePoolConfigurationDrift)
    }
}

// formal: blocked — Extract the original cached policy using the Layer 3 typed decoder and digest. | Kubernetes typed rules and Layer 3 codec | Carry exact provider scope and rules and retain the original deleting observation. | static_netpol_tests::retired_template_leaves_static_netpol_intact_and_op7_revive_succeeds_with_zero_template_gets
pub(super) fn extract_cached_static_netpol(
    config: &AgentSandboxConfig,
    actual: &NetworkPolicy,
) -> Result<CachedStaticNetPol> {
    extract_static_policy(
        actual,
        &config.namespace,
        &config.deployment,
        |ingress, egress| NativeTemplateNetworkPolicy::from_rules(ingress, egress).map_err(Into::into),
        isolation_profile_sha256,
        |policy| desired_static_network_policy(config, policy),
        || AdapterError::NativePoolConfigurationDrift,
    )
}

impl AgentSandboxPools {
    /// Idempotently ensure the deployment-scoped static `NetworkPolicy` exists and matches
    /// the desired rules. Uses 0 HTTP calls when `PoolReflectorCache` already holds an exact
    /// non-deleting match; on `409` or transport uncertainty performs an O(1) GET + verify.
    /// Each create it attempts is recorded in `trace` before it is sent, and
    /// stays unanswered there unless the provider answers that create itself.
    // formal: blocked — Use the exact cached policy or ensure the deterministic provider name. | Layer 3 typed policy, reflector and provider errors | Preserve cache matching, trace order and original scope and receipt fields. | static_netpol_tests::a_guarded_network_policy_post_is_sent_once_and_a_504_stays_unanswered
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
            if cached_static_policy_rules_match(
                cached.deleting,
                cached.policy.ingress(),
                cached.policy.egress(),
                policy.ingress(),
                policy.egress(),
            ) {
                return Ok(StaticNetworkPolicyReceipt {
                    name: cached.name,
                    uid: cached.uid,
                    resource_version: cached.resource_version,
                    isolation_profile_sha256: cached.isolation_profile_sha256,
                });
            }
        }
        let actual =
            ensure_named_static_policy(&self.network_policies, &desired, trace, |result| {
                crate::agent_sandbox::create_outcome::outcome(
                    cma_sandbox_adapter::CreatePolicy::Pool,
                    result,
                )
            })
            .await
            .map_err(|error| match error {
                StaticPolicyProviderError::Provider(error) => api_error(error),
                StaticPolicyProviderError::Build(error) => error.into(),
            })?;
        verify_static_network_policy_obj(&actual, &desired)?;
        static_policy_receipt(&actual, sha).map_err(rejected)
    }

    /// Verify static `NetworkPolicy` availability for a pool/sandbox Pod policy WITHOUT
    /// reading `SandboxTemplate` or `SandboxWarmPool` (0-HTTP when reflector cache is warm,
    /// O(1) single-object GET fallback otherwise).
    // formal: blocked — Check the exact cached or named policy before admitting a static-policy provider use. | Layer 3 typed Pod policy and reflector | Only absent policy skips observation. Preserve drift, missing-definition and provider refusals. | static_netpol_tests::retired_template_leaves_static_netpol_intact_and_op7_revive_succeeds_with_zero_template_gets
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
                if !cached_static_policy_rules_match(
                    cached.deleting,
                    cached.policy.ingress(),
                    cached.policy.egress(),
                    policy.ingress(),
                    policy.egress(),
                ) {
                    return Err(AdapterError::NativePoolConfigurationDrift);
                }
                return Ok(());
            }
        }
        let Some(actual) = get_named_static_policy(&self.network_policies, &desired.name_any())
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
