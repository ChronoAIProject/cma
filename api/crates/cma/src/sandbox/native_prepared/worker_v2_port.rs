//! Storage port contract and summary types for `NativePreparedWorkerV2`.

use layer2_core::{sandbox::WarmSandboxState, warm_pool::WarmPoolLane, SandboxId};
use layer3_adapter::HomeVolumeRequest;

use crate::store::warm_pools_v2::{
    adapter_contract::{CachedPoolView, DetachedHomeAuthority},
    ClaimGuardReceipt, WarmPoolV2Store,
};

/// Authoritative lane release and default-pool binding identity observed for a pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PreparedPoolIdentity {
    pub release_seq: u64,
    pub pool_id: Option<String>,
    pub template_name: Option<String>,
    pub pool_uid: Option<String>,
    pub template_uid: Option<String>,
}

impl PreparedPoolIdentity {
    pub(super) fn from_cached(release_seq: u64, pool: &CachedPoolView) -> Self {
        Self {
            release_seq,
            pool_id: Some(pool.pool_id.clone()),
            template_name: Some(pool.template_name.clone()),
            pool_uid: pool.pool_uid.clone(),
            template_uid: pool.template_uid.clone(),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct LaneSlotCounts {
    pub(super) old_image_slots: Vec<SandboxId>,
    pub(super) gen_mismatched_live: usize,
    pub(super) matching_live: usize,
    pub(super) retiring_slots: usize,
    pub(super) due_work: bool,
}

impl LaneSlotCounts {
    pub(super) fn classify(
        slots: &[PreparedSlotSummary],
        active_image: &str,
        identity: &PreparedPoolIdentity,
    ) -> Self {
        let mut out = Self::default();
        for slot in slots {
            match slot.state {
                WarmSandboxState::Retiring => {
                    out.retiring_slots += 1;
                    out.due_work = true;
                }
                WarmSandboxState::Preparing
                | WarmSandboxState::Bootstrapping
                | WarmSandboxState::Ready => {
                    if slot.image != active_image {
                        out.old_image_slots.push(slot.sandbox_id.clone());
                        out.due_work = true;
                    } else {
                        if slot.matches_target(active_image, identity) {
                            out.matching_live += 1;
                        } else {
                            out.gen_mismatched_live += 1;
                        }
                        out.due_work |= slot.state != WarmSandboxState::Ready;
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub(super) const fn needs_follow_up(&self, desired: usize) -> bool {
        self.matching_live > desired || self.gen_mismatched_live > 0 || self.retiring_slots > 0
    }
}

/// What woke the worker for its next pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Trigger {
    /// The PreparedBuffer hand-off: receipts, a cutover or a relayed Poke.
    Handoff,
    /// Any other cause, named as it is.
    Pass(crate::warm_pools_v2::metrics::PreparedPassCause),
}

/// Summary of a single non-terminal prepared sandbox slot in a lane buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedSlotSummary {
    pub sandbox_id: SandboxId,
    pub state: WarmSandboxState,
    pub image: String,
    pub pool_id: Option<String>,
    pub template_name: Option<String>,
    pub pool_uid: Option<String>,
    pub template_uid: Option<String>,
}

impl PreparedSlotSummary {
    pub(super) fn matches_target(&self, active_image: &str, target: &PreparedPoolIdentity) -> bool {
        if self.image != active_image {
            return false;
        }
        if let Some(pid) = target.pool_id.as_deref() {
            if self.pool_id.as_deref() != Some(pid) {
                return false;
            }
        }
        if let Some(tn) = target.template_name.as_deref() {
            if self.template_name.as_deref() != Some(tn) {
                return false;
            }
        }
        if let Some(puid) = target.pool_uid.as_deref() {
            if self.pool_uid.as_deref() != Some(puid) {
                return false;
            }
        }
        if let Some(tuid) = target.template_uid.as_deref() {
            if self.template_uid.as_deref() != Some(tuid) {
                return false;
            }
        }
        true
    }
}

/// Durable prepared-buffer storage port invoked by `NativePreparedWorkerV2`.
#[async_trait::async_trait]
pub(crate) trait PreparedBufferPort: Send + Sync {
    /// Whether the durable release admission authority still accepts `image` for `lane`.
    fn accepts_release(&self, _lane: WarmPoolLane, _image: &str) -> bool {
        true
    }

    /// List active (`Preparing`, `Bootstrapping`, `Ready`, `Retiring`) prepared slots for `lane`.
    async fn list_lane_slots(&self, lane: WarmPoolLane)
        -> Result<Vec<PreparedSlotSummary>, String>;

    /// Resolve authoritative binding UIDs for a selected pool ID on reflector cache miss.
    async fn resolve_pool_identity(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        release_seq: u64,
        active_pool_id: &str,
    ) -> Result<Option<PreparedPoolIdentity>, String>;

    /// Sync the durable prepared-buffer target document before retirement or refill.
    async fn sync_target(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        target: usize,
    ) -> Result<(), String>;

    /// Mark an old-image (`runtime_version != active_image`) unowned slot `Retiring` on cutover.
    /// Returns `true` only when a row actually transitioned.
    async fn mark_old_image_slot_retiring(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        identity: &PreparedPoolIdentity,
        sandbox_id: &SandboxId,
    ) -> Result<bool, String>;

    /// Atomically fence all four authority records and retire same-image slots whose
    /// pool/template name or UID differs from `identity` (unowned Ready, expired lease, CAS).
    async fn mark_generation_mismatched_slots_retiring(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        identity: &PreparedPoolIdentity,
        desired: usize,
    ) -> Result<usize, String>;

    /// Atomically fence all four authority records, recount matching live stock, and
    /// retire eligible high-ID unowned `Ready` surplus slots with expired-lease revision CAS.
    async fn mark_excess_slots_retiring(
        &self,
        lane: WarmPoolLane,
        active_image: &str,
        identity: &PreparedPoolIdentity,
        desired: usize,
    ) -> Result<usize, String>;

    async fn reserve_home_request(
        &self,
        lane: WarmPoolLane,
        image: &str,
        sandbox: &SandboxId,
    ) -> Result<HomeVolumeRequest, String>;

    /// Publish the reservation and settle adoption under the same durable guard.
    async fn commit_claimed_slot(
        &self,
        store: &dyn WarmPoolV2Store,
        slot: PreparedSlotAdoption<'_>,
    ) -> Result<Option<String>, String>;

    /// Sync the admission plan and advance this lane's due reserved work.
    /// Returns `true` if at least one work step ran.
    async fn advance_lane(
        &self,
        lane: WarmPoolLane,
        image: &str,
        target: usize,
    ) -> Result<bool, String>;
}

pub(crate) struct PreparedSlotAdoption<'a> {
    pub lane: WarmPoolLane,
    pub sandbox_id: &'a SandboxId,
    pub image: &'a str,
    pub authority: &'a DetachedHomeAuthority,
    pub claim: &'a ClaimGuardReceipt,
    pub now_ms: i64,
}

/// Desired steady-state prepared buffer counts per lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreparedBufferTargets {
    pub agent: usize,
    pub machine: usize,
}

impl PreparedBufferTargets {
    pub(crate) const fn for_lane(self, lane: WarmPoolLane) -> usize {
        match lane {
            WarmPoolLane::Agent => self.agent,
            WarmPoolLane::Machine => self.machine,
        }
    }
}

/// Counters emitted by one `reconcile_once` pass for observability and unit verification.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PreparedReconcileSummary {
    pub drained_for_cutover: usize,
    pub drained_for_surplus: usize,
    pub refilled: usize,
    pub aborted: usize,
    pub skipped_no_pool: usize,
}

impl PreparedReconcileSummary {
    pub(super) const fn has_activity(self) -> bool {
        self.drained_for_cutover > 0
            || self.drained_for_surplus > 0
            || self.refilled > 0
            || self.aborted > 0
            || self.skipped_no_pool > 0
    }
}
