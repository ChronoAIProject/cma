//! Layer-3 warm-pool v2 adapter boundary contract.
//!
//! Mirrors the `layer3_adapter::agent_sandbox` WP-1 v2 types and port methods
//! 1:1 so WP-2 compiles standalone before WP-1 merges and bridges trivially to
//! the concrete Kubernetes `AgentSandboxPools` implementation on integration.

use layer2_core::warm_pool::{WarmPoolLane, WarmPoolMode};
use layer3_adapter::{HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

/// Fencing metadata persisted on a warm pool claim request for K8s admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct V2ClaimFence {
    pub pool_id: String,
    pub op_id: String,
    pub op_fence: u64,
    pub claim_key: String,
    pub sandbox_id: String,
}

/// Request to execute a single claim-and-adopt round trip against a v2 pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct V2ClaimRequest {
    pub claim_name: String,
    pub sandbox_id: String,
    pub pool_id: String,
    pub template_name: String,
    pub fence: V2ClaimFence,
    pub home_volume_request: HomeVolumeRequest,
    pub runtime_generation: u64,
}

/// Detached native runtime and storage authority returned by `claim_and_adopt_once`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
}

/// Physical removal proof required before a `Removing` pool transitions to `Retired`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PoolRemovalStatus {
    InProgress {
        remaining_pods: u32,
        claim_count: u32,
    },
    ConfirmedAbsent {
        evidence_id: String,
    },
}

/// Fencing labels/annotations carried on pool ensure and scale mutations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PoolFenceMetadata {
    pub pool_id: String,
    pub op_fence: u64,
    pub image: String,
    pub lane: Option<WarmPoolLane>,
    pub mode: WarmPoolMode,
}

/// Desired K8s warm pool specification reconciled by WP-3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PoolReconcileSpec {
    pub pool_id: String,
    pub image: String,
    pub target_replicas: u32,
    pub fence: PoolFenceMetadata,
}

/// Zero-HTTP snapshot served from the Layer-3 informer/reflector cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CachedPoolView {
    pub pool_id: String,
    pub template_name: String,
    pub image: String,
    pub lane: Option<WarmPoolLane>,
    pub mode: WarmPoolMode,
    pub spec_replicas: u32,
    pub ready_replicas: u32,
    pub op_fence: u64,
    pub observed_at_ms: i64,
}

/// Layer-3 port used by WP-2 (`provision_pool_v2`, `outbox`, `worker_v2`) and WP-3 reconcilers.
#[async_trait::async_trait]
pub(crate) trait NativePoolControlV2Port: Send + Sync {
    /// Zero-HTTP cache lookup for a ready pool matching `image` and optional `lane`.
    fn select_cached(&self, image: &str, lane: Option<WarmPoolLane>) -> Option<CachedPoolView>;

    /// Zero-HTTP cache lookup by exact `pool_id`.
    fn get_cached(&self, pool_id: &str) -> Option<CachedPoolView>;

    /// Whether the underlying reflector has completed its initial list/sync.
    fn is_synced(&self) -> bool;

    /// Monotonic generation watch notified whenever the pool cache observes an update.
    fn watch_changed(&self) -> watch::Receiver<u64>;

    /// Idempotently ensure the template and warm pool object exist with fenced metadata.
    async fn ensure_pool(&self, spec: &PoolReconcileSpec)
        -> layer3_adapter::Result<CachedPoolView>;

    /// Patch warm pool replica count under the caller's fence metadata.
    async fn patch_pool_replicas(
        &self,
        pool_id: &str,
        replicas: u32,
        fence: &PoolFenceMetadata,
    ) -> layer3_adapter::Result<()>;

    /// Delete the pool object and confirm zero pods and claims remain before retiring.
    async fn delete_pool_and_confirm_absent(
        &self,
        pool_id: &str,
    ) -> layer3_adapter::Result<PoolRemovalStatus>;

    /// Create claim, wait for bound pod/sandbox, stamp detached ownership, and delete claim.
    async fn claim_and_adopt_once(
        &self,
        req: &V2ClaimRequest,
    ) -> layer3_adapter::Result<DetachedHomeAuthority>;

    /// Delete an aborted claim (and any bound unowned pod/sandbox) and prove absence.
    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        last_known_sandbox_name: Option<&str>,
    ) -> layer3_adapter::Result<AbortedClaimAbsence>;
}
