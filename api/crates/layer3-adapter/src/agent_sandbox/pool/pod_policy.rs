//! Preserve the concrete Layer 3 Pod policy API.

use super::{AgentSandboxConfig, NativePoolSpec, Result};
use cma_sandbox_adapter::native_pool_pod_policy as adapter;

pub use adapter::NativeFsGroupChangePolicy;
pub type NativePoolPodPolicy =
    adapter::NativePoolPodPolicy<super::super::NativeTemplateNetworkPolicy>;

impl From<&AgentSandboxConfig> for NativePoolPodPolicy {
    // formal: no decision — Copy the original native template fields, including absence.
    fn from(config: &AgentSandboxConfig) -> Self {
        Self {
            runtime_class: config.runtime_class.clone(),
            service_account: config.service_account.clone(),
            image_pull_secrets: config.image_pull_secrets.clone(),
            template_network_policy: config.template_network_policy.clone(),
            fs_group_change_policy: config.template_fs_group_change_policy,
        }
    }
}

// formal: core — Forward the exact old Pod policy and spec to the shared provider digest. | cma_sandbox_adapter::native_pool_pod_policy::policy_digest
pub(super) fn policy_digest(
    namespace: &str,
    deployment: &str,
    policy: &NativePoolPodPolicy,
    spec: &NativePoolSpec,
) -> Result<String> {
    adapter::policy_digest(namespace, deployment, policy, spec).map_err(Into::into)
}
