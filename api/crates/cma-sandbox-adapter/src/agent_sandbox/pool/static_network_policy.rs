//! Verify the original typed Kubernetes NetworkPolicy evidence.

use std::collections::BTreeMap;

use cma_runtime_wire::{provider_finality::digest, runtime_failure::WireValueError};
use k8s_openapi::{
    api::networking::v1::{
        NetworkPolicy, NetworkPolicyEgressRule, NetworkPolicyIngressRule, NetworkPolicySpec,
    },
    apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta},
};
use kube::{Api, ResourceExt};
use sha2::{Digest, Sha256};

use super::{
    reflector_cache::CachedStaticNetPol,
    static_network_policy_rules::{
        static_network_policy_cache_matches, static_network_policy_cached_identity,
        static_network_policy_identity_matches, static_network_policy_rules_match,
        static_network_policy_value_matches,
    },
    v2_trace::{PoolReconcileTrace, ProviderWrite},
    OWNER_LABEL,
};
use crate::{
    native_allocation_dispatch::raw_create_once, runtime_dispatch_policy::dispatch_metadata_matches,
    CreateDisposition,
};

// formal: blocked — Compare the actual named NetworkPolicy with the original requested object. | Kubernetes typed metadata and rule equality | Preserve labels and annotations as a requested subset and keep the exact selector, policy types and ingress/egress normalization. | native_static_network_policy::static_policy_admits_only_the_requested_scope_and_rules
pub fn static_network_policy_matches(actual: &NetworkPolicy, desired: &NetworkPolicy) -> bool {
    if !static_network_policy_identity_matches(
        &actual.name_any(),
        desired.metadata.name.as_deref().unwrap_or_default(),
        actual.metadata.namespace.as_deref(),
        desired.metadata.namespace.as_deref(),
        actual.metadata.deletion_timestamp.is_some(),
        actual.metadata.uid.as_deref(),
        actual.metadata.resource_version.as_deref(),
        actual
            .metadata
            .owner_references
            .as_ref()
            .is_some_and(|owners| !owners.is_empty()),
    ) {
        return false;
    }
    let labels = desired.labels().iter().map(|(key, expected)| {
        (expected.as_str(), actual.labels().get(key).map(String::as_str))
    });
    let annotations = desired.annotations().iter().map(|(key, expected)| {
        (
            expected.as_str(),
            actual.annotations().get(key).map(String::as_str),
        )
    });
    if !dispatch_metadata_matches(labels.chain(annotations)) {
        return false;
    }
    let (Some(actual), Some(desired)) = (actual.spec.as_ref(), desired.spec.as_ref()) else {
        return false;
    };
    static_policy_spec_matches(actual, desired)
}

// formal: blocked — Compare the two original Kubernetes policy specs field by field. | Generated Kubernetes structural PartialEq | Selector and policy types compare as supplied. Normalize absent ingress and egress to empty and retain the ordered typed rules on each side. | native_static_network_policy::static_policy_admits_only_the_requested_scope_and_rules
fn static_policy_spec_matches(actual: &NetworkPolicySpec, desired: &NetworkPolicySpec) -> bool {
    static_network_policy_rules_match(
        actual.pod_selector == desired.pod_selector,
        actual.policy_types == desired.policy_types,
        actual.ingress.as_deref().unwrap_or_default()
            == desired.ingress.as_deref().unwrap_or_default(),
        actual.egress.as_deref().unwrap_or_default()
            == desired.egress.as_deref().unwrap_or_default(),
    )
}

// formal: blocked — Compare the original observed and requested typed traffic rules before using the cache. | Generated Kubernetes slice PartialEq | Match ingress and egress independently and reject a deleting entry. | native_static_network_policy::cached_static_policy_compares_both_original_rule_lists
pub fn cached_static_policy_rules_match(
    deleting: bool,
    actual_ingress: &[NetworkPolicyIngressRule],
    actual_egress: &[NetworkPolicyEgressRule],
    desired_ingress: &[NetworkPolicyIngressRule],
    desired_egress: &[NetworkPolicyEgressRule],
) -> bool {
    static_network_policy_cache_matches(
        deleting,
        actual_ingress == desired_ingress,
        actual_egress == desired_egress,
    )
}

pub use super::management_definition::STATIC_NETPOL_LABEL;
pub const STATIC_NETPOL_DIGEST_ANNOTATION: &str = "cma/isolation-profile-sha256";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticNetworkPolicyReceipt {
    pub name: String,
    pub uid: String,
    pub resource_version: String,
    pub isolation_profile_sha256: String,
}

pub enum StaticPolicyProviderError {
    Provider(kube::Error),
    Build(WireValueError),
}

// formal: blocked — Derive the original unrestricted isolation sentinel. | SHA-256 and hex | Use the original byte domain and lowercase encoding. | native_static_network_policy::static_policy_names_retain_the_full_digest_gate
pub fn unrestricted_isolation_profile_sha256() -> String {
    format!("{:x}", Sha256::digest(b"cma-static-netpol-v1:unrestricted"))
}

// formal: blocked — Use the original checked digest prefix to name the static policy. | Wire digest and string formatting | Only a full valid digest can supply the label-sized name. | native_static_network_policy::static_policy_names_retain_the_full_digest_gate
pub fn static_network_policy_name(sha: &str) -> Option<String> {
    profile_label_value(sha).map(|prefix| format!("cma-netpol-{prefix}"))
}

// formal: blocked — Require the original full Wire digest before taking its original prefix. | Wire digest and string slicing | Preserve the lowercase SHA-256 boundary and 48-character prefix. | native_static_network_policy::static_policy_names_retain_the_full_digest_gate
pub fn profile_label_value(sha: &str) -> Option<&str> {
    digest(sha).then(|| &sha[..48])
}

// formal: blocked — Build the exact deployment-scoped NetworkPolicy from the original typed rules. | Kubernetes NetworkPolicy | Preserve namespace, managed labels, exact selector and ordered ingress and egress. | native_static_network_policy::static_policy_admits_only_the_requested_scope_and_rules
pub fn desired_static_policy(
    namespace: &str,
    deployment: &str,
    sha: &str,
    ingress: &[NetworkPolicyIngressRule],
    egress: &[NetworkPolicyEgressRule],
) -> Option<NetworkPolicy> {
    let label_value = profile_label_value(sha)?.to_owned();
    let name = static_network_policy_name(sha)?;
    Some(NetworkPolicy {
        metadata: ObjectMeta {
            name: Some(name),
            namespace: Some(namespace.to_owned()),
            labels: Some(BTreeMap::from([
                (OWNER_LABEL.to_owned(), deployment.to_owned()),
                (STATIC_NETPOL_LABEL.to_owned(), label_value.clone()),
            ])),
            annotations: Some(BTreeMap::from([(
                STATIC_NETPOL_DIGEST_ANNOTATION.to_owned(),
                sha.to_owned(),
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
            ingress: Some(ingress.to_vec()),
            egress: Some(egress.to_vec()),
        }),
    })
}

// formal: blocked — Verify the observed static policy before publishing a reflector value. | Kubernetes typed metadata and Layer 3 typed decode and digest | Rebuild the same desired object before accepting, preserve exact identity and retain the actual deleting marker. | native_static_network_policy::static_policy_admits_only_the_requested_scope_and_rules
pub fn extract_static_policy<P, E>(
    actual: &NetworkPolicy,
    namespace: &str,
    deployment: &str,
    decode: impl FnOnce(Vec<NetworkPolicyIngressRule>, Vec<NetworkPolicyEgressRule>) -> Result<P, E>,
    isolation_digest: impl FnOnce(&P) -> Result<String, E>,
    desired: impl FnOnce(&P) -> Result<NetworkPolicy, E>,
    drift: impl Fn() -> E,
) -> Result<CachedStaticNetPol<P>, E> {
    if !static_network_policy_cached_identity(
        actual.metadata.namespace.as_deref(),
        namespace,
        actual.labels().get(OWNER_LABEL).map(String::as_str),
        deployment,
        actual
            .metadata
            .owner_references
            .as_ref()
            .is_some_and(|owners| !owners.is_empty()),
    ) {
        return Err(drift());
    }
    let uid = actual
        .uid()
        .filter(|value| !value.is_empty())
        .ok_or_else(&drift)?;
    let version = actual
        .resource_version()
        .filter(|value| !value.is_empty())
        .ok_or_else(&drift)?;
    let sha = actual
        .annotations()
        .get(STATIC_NETPOL_DIGEST_ANNOTATION)
        .filter(|value| digest(value))
        .cloned()
        .ok_or_else(&drift)?;
    let spec = actual.spec.as_ref().ok_or_else(&drift)?;
    let policy = decode(
        spec.ingress.clone().unwrap_or_default(),
        spec.egress.clone().unwrap_or_default(),
    )?;
    if !static_network_policy_value_matches(Some(&sha), &isolation_digest(&policy)?) {
        return Err(drift());
    }
    let desired = desired(&policy)?;
    let mut normalized = actual.clone();
    normalized.metadata.deletion_timestamp = None;
    if !static_network_policy_matches(&normalized, &desired) {
        return Err(drift());
    }
    Ok(CachedStaticNetPol {
        name: actual.name_any(),
        uid,
        resource_version: version,
        isolation_profile_sha256: sha,
        policy,
        deleting: actual.metadata.deletion_timestamp.is_some(),
    })
}

// formal: blocked — Read exactly the deterministic policy name. | Kubernetes GET | Preserve exact missing and provider error results. | native_static_network_policy::static_policy_sends_once_and_reads_back_after_refusal
pub async fn get_named_static_policy(
    policies: &Api<NetworkPolicy>,
    name: &str,
) -> kube::Result<Option<NetworkPolicy>> {
    policies.get_opt(name).await
}

// formal: blocked — Ensure the exact named provider policy and retain the original send trace. | Kube GET and single-dispatch POST | Only absence sends, the direct result alone sets its outcome, and any failure reads the original name again. | native_static_network_policy::static_policy_sends_once_and_reads_back_after_refusal
pub async fn ensure_named_static_policy(
    policies: &Api<NetworkPolicy>,
    desired: &NetworkPolicy,
    trace: &mut PoolReconcileTrace,
    classify: impl FnOnce(&kube::Result<NetworkPolicy>) -> CreateDisposition,
) -> Result<NetworkPolicy, StaticPolicyProviderError> {
    let name = desired.name_any();
    if let Some(existing) = get_named_static_policy(policies, &name)
        .await
        .map_err(StaticPolicyProviderError::Provider)?
    {
        return Ok(existing);
    }
    trace.create_sent(ProviderWrite::NetworkPolicyCreate);
    let created = raw_create_once(policies, desired)
        .await
        .map_err(StaticPolicyProviderError::Build)?;
    trace.create_answered(ProviderWrite::NetworkPolicyCreate, classify(&created));
    match created {
        Ok(created) => Ok(created),
        Err(error) => get_named_static_policy(policies, &name)
            .await
            .map_err(StaticPolicyProviderError::Provider)?
            .ok_or(StaticPolicyProviderError::Provider(error)),
    }
}

// formal: blocked — Project the verified provider identity and original isolation digest into the receipt. | Kubernetes metadata | Preserve the original missing-UID and missing-version errors and exact digest. | native_static_network_policy::static_policy_admits_only_the_requested_scope_and_rules
pub fn static_policy_receipt(
    actual: &NetworkPolicy,
    isolation_profile_sha256: String,
) -> Result<StaticNetworkPolicyReceipt, &'static str> {
    Ok(StaticNetworkPolicyReceipt {
        name: actual.name_any(),
        uid: actual.uid().ok_or("static NetworkPolicy UID missing")?,
        resource_version: actual
            .resource_version()
            .ok_or("static NetworkPolicy resourceVersion missing")?,
        isolation_profile_sha256,
    })
}
