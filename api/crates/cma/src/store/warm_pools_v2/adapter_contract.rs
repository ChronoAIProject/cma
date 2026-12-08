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
#[derive(Debug, Clone, PartialEq, Eq)]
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

#[derive(Serialize)]
#[serde(untagged)]
enum HomeReceiptWireRef<'a> {
    Compact { volume_id: &'a str },
    Full(&'a HomeVolumeReceipt),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompactHomeReceipt {
    volume_id: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum HomeReceiptWireOwned {
    Full(HomeVolumeReceipt),
    Compact(CompactHomeReceipt),
}

#[derive(Serialize)]
struct DetachedHomeAuthorityWireRef<'a> {
    claim_name: &'a str,
    claim_uid: &'a str,
    sandbox_name: &'a str,
    sandbox_uid: &'a str,
    pvc_name: &'a str,
    pvc_uid: &'a str,
    pool_id: &'a str,
    image: &'a str,
    home_attachment: &'a HomeVolumeAttachment,
    home_receipt: HomeReceiptWireRef<'a>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DetachedHomeAuthorityWireOwned {
    claim_name: String,
    claim_uid: String,
    sandbox_name: String,
    sandbox_uid: String,
    pvc_name: String,
    pvc_uid: String,
    pool_id: String,
    image: String,
    home_attachment: HomeVolumeAttachment,
    home_receipt: HomeReceiptWireOwned,
}

impl Serialize for DetachedHomeAuthority {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let home_receipt = if self.home_receipt == self.home_attachment.receipt {
            HomeReceiptWireRef::Compact {
                volume_id: self.home_receipt.volume_id.as_str(),
            }
        } else {
            HomeReceiptWireRef::Full(&self.home_receipt)
        };
        DetachedHomeAuthorityWireRef {
            claim_name: &self.claim_name,
            claim_uid: &self.claim_uid,
            sandbox_name: &self.sandbox_name,
            sandbox_uid: &self.sandbox_uid,
            pvc_name: &self.pvc_name,
            pvc_uid: &self.pvc_uid,
            pool_id: &self.pool_id,
            image: &self.image,
            home_attachment: &self.home_attachment,
            home_receipt,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for DetachedHomeAuthority {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = DetachedHomeAuthorityWireOwned::deserialize(deserializer)?;
        let home_receipt = match raw.home_receipt {
            HomeReceiptWireOwned::Full(receipt) => receipt,
            HomeReceiptWireOwned::Compact(compact) => {
                if compact.volume_id != raw.home_attachment.receipt.volume_id {
                    return Err(serde::de::Error::custom(
                        "compact home_receipt volume_id disagrees with home_attachment.receipt",
                    ));
                }
                raw.home_attachment.receipt.clone()
            }
        };
        Ok(Self {
            claim_name: raw.claim_name,
            claim_uid: raw.claim_uid,
            sandbox_name: raw.sandbox_name,
            sandbox_uid: raw.sandbox_uid,
            pvc_name: raw.pvc_name,
            pvc_uid: raw.pvc_uid,
            pool_id: raw.pool_id,
            image: raw.image,
            home_attachment: raw.home_attachment,
            home_receipt,
        })
    }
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
