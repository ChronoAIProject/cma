//! Concrete native request vocabulary shared by the Home provider effects.

pub(crate) use cma_runtime_wire::agent_sandbox::network_policy::NativeTemplateNetworkPolicy;
pub(crate) use crate::pool_model_records::NativePoolSpec;
pub(crate) use crate::native_pool_pod_policy::NativeFsGroupChangePolicy;
pub(crate) use crate::NativePoolClaimRequest;
pub(crate) type NativePoolBinding = crate::pool_model_records::NativePoolBinding<NativePoolSpec, NativeTemplateNetworkPolicy>;
pub(crate) type NativePoolClaim = cma_runtime_wire::agent_sandbox::pool::claim::NativePoolClaim<NativePoolClaimRequest>;
pub(crate) type NativePoolHomeOrigin = cma_runtime_wire::agent_sandbox::pool::home_origin::NativePoolHomeOrigin<NativePoolClaimRequest>;
pub(crate) type NativePoolPodPolicy = crate::native_pool_pod_policy::NativePoolPodPolicy<NativeTemplateNetworkPolicy>;
