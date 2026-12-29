//! Pure ownership and label matchers shared by orphan claim and home cleanup.
use super::NativePoolBinding;
use kube::{Resource, ResourceExt};

pub(super) const POOL_LABEL: &str = "agents.x-k8s.io/warm-pool-sandbox";
pub(super) const CLAIM_UID_LABEL: &str = "agents.x-k8s.io/claim-uid";

pub(super) fn warm_pool_label_matches<K: Resource>(
    resource: &K,
    pool_name: &str,
    pool_hash: &str,
) -> bool {
    resource
        .labels()
        .get(POOL_LABEL)
        .is_some_and(|value| value == pool_hash || value == pool_name)
}

pub(super) fn owners<K: kube::Resource>(
    resource: &K,
) -> &[k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference] {
    resource
        .meta()
        .owner_references
        .as_deref()
        .unwrap_or_default()
}

pub(super) fn associated<K: kube::Resource>(resource: &K, binding: &NativePoolBinding) -> bool {
    let pool_hash = super::super::pods::name_hash(&binding.name);
    let template_hash = super::super::pods::name_hash(&binding.template_name);
    let labels = resource.labels();
    resource
        .name_any()
        .starts_with(&format!("{}-", binding.name))
        || resource
            .name_any()
            .starts_with(&format!("home-{}-", binding.name))
        || labels
            .get("cma/pool-config")
            .is_some_and(|s| s == &binding.config_sha256[..52])
        || labels
            .values()
            .any(|s| s == &pool_hash || s == &template_hash)
        || resource
            .annotations()
            .values()
            .any(|s| s == &binding.template_name || s == &binding.uid)
        || owners(resource).iter().any(|o| {
            o.uid == binding.uid
                || o.uid == binding.template_uid
                || o.name == binding.name
                || o.name == binding.template_name
        })
}
