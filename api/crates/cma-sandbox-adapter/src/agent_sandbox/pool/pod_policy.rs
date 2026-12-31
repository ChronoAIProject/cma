//! Persisted Pod capabilities keep retained pool templates and digests immutable.
use super::pod_policy_rules::{pool_policy_schema, PoolPolicySchema};
use cma_runtime_wire::{
    provider_finality::provider_request_digest, runtime_failure::WireValueError,
};
use serde::{Deserialize, Serialize};

/// Pinned Kubernetes setting used by native pool templates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeFsGroupChangePolicy {
    OnRootMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Network: Deserialize<'de>"))]
pub struct NativePoolPodPolicy<Network> {
    pub runtime_class: Option<String>,
    pub service_account: String,
    pub image_pull_secrets: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_network_policy: Option<Network>,
    // Missing means the historical Kubernetes default, including its original
    // template bytes and pool identity. Never fill this from current defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fs_group_change_policy: Option<NativeFsGroupChangePolicy>,
}

// formal: blocked — Encode the exact original tuple for each retained policy schema. | Runtime Wire provider digest and Serde | Preserve the original tuple order, tag and typed network and filesystem inputs. | pod_policy::native_pool_policy_keeps_the_four_serialization_shapes
pub fn policy_digest(
    namespace: &str,
    deployment: &str,
    policy: &NativePoolPodPolicy<impl Serialize>,
    spec: &impl Serialize,
) -> Result<String, WireValueError> {
    let original = (
        "native-pool-v1",
        namespace,
        deployment,
        &policy.runtime_class,
        &policy.service_account,
        &policy.image_pull_secrets,
        spec,
    );
    match pool_policy_schema(
        policy.template_network_policy.as_ref(),
        policy.fs_group_change_policy,
    ) {
        PoolPolicySchema::V1 => provider_request_digest(&original),
        PoolPolicySchema::V2(network) => {
            provider_request_digest(&("native-pool-v2", original, network))
        }
        PoolPolicySchema::V3(network, fs_group) => {
            provider_request_digest(&("native-pool-v3", original, network, fs_group))
        }
    }
}
