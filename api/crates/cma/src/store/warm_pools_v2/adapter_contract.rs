//! Layer-3 warm-pool v2 adapter boundary contract.
//!
//! The store and workers use this port for claim and cleanup operations.
//! The bridge maps its request and response types to
//! the Kubernetes operations implemented by `AgentSandboxPools`.

use layer2_core::warm_pool::{WarmPoolLane, WarmPoolMode};
use layer3_adapter::{
    agent_sandbox::{AbortedClaimCheckpoint, V2ClaimFence},
    HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest,
};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

/// Provider fence bound to the identities of the durable claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClaimAuthority {
    pub pool_id: String,
    pub sandbox_id: String,
    pub fence: V2ClaimFence,
}

/// Request to execute a single claim-and-adopt round trip against a v2 pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct V2ClaimRequest {
    pub sandbox_id: String,
    pub pool_id: String,
    pub template_name: String,
    pub authority: ClaimAuthority,
    pub home_volume_request: HomeVolumeRequest,
    pub runtime_generation: u64,
}

/// Detached native runtime and storage authority returned by `claim_and_adopt_once`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DetachedHomeAuthority {
    pub claim_name: String,
    pub claim_uid: String,
    pub sandbox_name: String,
    pub sandbox_uid: String,
    pub pvc_name: String,
    pub pvc_uid: String,
    pub pool_id: String,
    pub image: String,
    pub home_attachment: HomeVolumeAttachment,
    pub home_receipt: HomeVolumeReceipt,
}

/// Physical absence proof required before `PoolClaimCleanup` may decrement `active_claims`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AbortedClaimAbsence {
    ConfirmedAbsent { evidence_id: String },
    StillTerminating,
    NeedsCheckpoint(AbortedClaimCheckpoint),
}

/// Zero-HTTP snapshot served from the Layer-3 informer/reflector cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CachedPoolView {
    pub pool_id: String,
    pub template_name: String,
    pub pool_uid: Option<String>,
    pub template_uid: Option<String>,
    pub image: String,
    pub lane: Option<WarmPoolLane>,
    pub mode: WarmPoolMode,
    pub spec_replicas: u32,
    pub ready_replicas: u32,
    pub op_fence: u64,
    pub observed_at_ms: i64,
}

/// Layer 3 operations for provisioning, prepared-buffer work, and outbox cleanup.
#[async_trait::async_trait]
pub(crate) trait NativePoolControlV2Port: Send + Sync {
    /// Zero-HTTP cache lookup for a ready pool matching `image` and optional `lane`.
    fn select_cached(&self, image: &str, lane: Option<WarmPoolLane>) -> Option<CachedPoolView>;

    /// Zero-HTTP cache lookup by exact `pool_id`.
    fn get_cached(&self, pool_id: &str) -> Option<CachedPoolView>;

    /// Zero-HTTP cache lookup matching exact logical shape and pod policy across generations.
    fn select_cached_matching(
        &self,
        _spec: &layer3_adapter::agent_sandbox::NativePoolSpec,
        _pod_policy: &layer3_adapter::agent_sandbox::NativePoolPodPolicy,
    ) -> Option<CachedPoolView> {
        None
    }

    /// Monotonic generation watch notified whenever the pool cache observes an update.
    fn watch_changed(&self) -> watch::Receiver<u64>;

    /// Create claim, wait for bound pod/sandbox, stamp detached ownership, and delete claim.
    async fn claim_and_adopt_once(
        &self,
        req: &V2ClaimRequest,
    ) -> layer3_adapter::Result<DetachedHomeAuthority>;

    /// Delete an aborted claim (and any bound unowned pod/sandbox) and prove absence.
    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        checkpoint: &AbortedClaimCheckpoint,
    ) -> layer3_adapter::Result<AbortedClaimAbsence>;
}
