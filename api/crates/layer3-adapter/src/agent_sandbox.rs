//! Layer 3 compatibility exports for the native Sandbox Adapter.

pub use cma_sandbox_adapter::native_agent_sandbox::{
    initialize_metrics, isolation_profile_sha256, native_member_identity,
    resolve_kubernetes_connection, static_network_policy_name,
    unrestricted_isolation_profile_sha256, v2_claim_name, with_initial_native_home_readiness_recheck,
    with_initial_relay_readiness_retry, AbortedClaimAbsence, AbortedClaimCheckpoint,
    AgentSandboxClient, AgentSandboxConfig, AgentSandboxPools, CachedPoolView, CachedStaticNetPol,
    DetachedHomeAuthority, MetricCandidate, MetricCandidates, MetricIdentity, MetricRuntime,
    MockNativePoolControlV2, MockWarmPoolAdapter, MockWarmPoolFault, NativeClaimGuardReason,
    NativeFsGroupChangePolicy, NativeHomeSnapshotObservation, NativeHomeSnapshotRequest,
    NativeHomeSnapshotSource, NativeHomeVolumes, NativeKubernetesConnection, NativePoolBinding,
    NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup, NativePoolConfiguration,
    NativePoolControl, NativePoolControlV2, NativePoolHomeOrigin, NativePoolMember,
    NativePoolPodPolicy, NativePoolSpec, NativePoolSpecValidation, NativePoolStatus,
    NativeReadinessObservation, NativeTemplateNetworkPolicy, PodBinding, PoolFenceMetadata,
    PoolProjection, PoolReconcileSpec, PoolReconcileTrace, PoolReflectorCache, PoolReflectorHandle,
    PoolRemovalStatus, PoolWriteDecision, ProviderWrite, ReflectorHealth, RemoteKubernetesAuth,
    RemoteKubernetesConfig, RetainedStartupPolicyPredecessor, RetainedStartupPolicyUpgrade,
    RuntimeCapacityAuthority, RuntimeCapacityConfig, RuntimeCapacityFailure, RuntimeCapacityReason,
    RuntimePermitKind, RuntimeStream, RuntimeWorkloadClass, RuntimeWorkloadScope,
    StaticNetworkPolicyReceipt, V2ClaimFence, V2ClaimRequest, STATIC_NETPOL_DIGEST_ANNOTATION,
    STATIC_NETPOL_LABEL,
};

pub(crate) use cma_sandbox_adapter::capacity::RuntimePermit;
pub(crate) use cma_sandbox_adapter::runtime_stream::RuntimeStreamAdmission as RuntimeStreamKind;
pub(crate) use cma_sandbox_adapter::startup_termination::{startup_boot_identity, startup_incarnation};
pub(crate) use cma_sandbox_adapter::target_startup::TargetStartupExpectation;
pub(crate) use cma_sandbox_adapter::{funding, provision_timing, resume_timing, OWNER_LABEL};
