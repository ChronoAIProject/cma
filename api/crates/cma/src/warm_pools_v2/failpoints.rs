//! Warm Pool v2 qualification failpoints (FP1–FP6).
//!
//! Each boundary offers the identities an operator may arm it by: the claim key,
//! Sandbox id and (qualification builds) Sandbox name for a claim, the pool id
//! (or `candidate:<lane>` for a staged lane candidate) for a reconcile, and
//! `lane:<lane>` for a promotion. FP2 sits in Layer 3 and is observed through
//! the qualification control socket (`qual_ctl`). Only a `qualification-hooks`
//! build consults the arm registry; default builds never hold.
use cma_qualification::failpoint::{WarmPoolHolder, WarmPoolPoint};
use layer2_core::warm_pool::{PoolOpLease, WarmPoolLane, WarmPoolMode, WarmPoolStatus};

use super::ports::PoolTargetRecord;
use crate::store::warm_pools_v2::{Op1BClaimGuardInput, WarmPoolV2Store};

/// FP5: hold a leased reconcile before its first provider write, armed by
/// pool id or staged candidate. A qualification build first records the held
/// lease, so a later control command binds to exactly this operation. Returns
/// the hold id when an arm held it.
pub(crate) async fn before_provider_write(
    held: &PoolTargetRecord,
    lease: &PoolOpLease,
) -> Option<u64> {
    #[cfg(feature = "qualification-hooks")]
    fp5::capture(held, lease);
    let pool_id = held.target.pool_id.as_str();
    let candidate = candidate_selector(held);
    let selectors: Vec<&str> = [Some(pool_id), candidate.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    let holder = WarmPoolHolder {
        op_id: Some(lease.op_id.as_str()),
        op_fence: Some(lease.op_fence),
        pool_id: Some(pool_id),
        ..WarmPoolHolder::default()
    };
    reach(
        WarmPoolPoint::ReconcileBeforeProviderWrite,
        &selectors,
        holder,
    )
    .await
}

/// The leases FP5 offered to the arm registry (`qualification-hooks` only).
#[cfg(feature = "qualification-hooks")]
pub(crate) mod fp5 {
    use std::collections::VecDeque;
    use std::sync::{Mutex, PoisonError};

    use layer2_core::warm_pool::PoolOpLease;
    use layer3_adapter::agent_sandbox::NativePoolBinding;

    use super::PoolTargetRecord;

    /// Recent FP5 operations kept for binding; the oldest is forgotten first.
    const MAX_CAPTURES: usize = 256;

    static CAPTURES: Mutex<VecDeque<Capture>> = Mutex::new(VecDeque::new());

    /// One leased reconcile exactly as it reached FP5.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct Capture {
        pub(crate) pool_id: String,
        pub(crate) lease: PoolOpLease,
        /// The provider binding its durable record named when it took the lease.
        pub(crate) binding: Option<NativePoolBinding>,
    }

    pub(super) fn capture(held: &PoolTargetRecord, lease: &PoolOpLease) {
        let capture = Capture {
            pool_id: held.target.pool_id.clone(),
            lease: lease.clone(),
            binding: held.binding.clone(),
        };
        let mut captures = CAPTURES.lock().unwrap_or_else(PoisonError::into_inner);
        if captures.len() >= MAX_CAPTURES {
            captures.pop_front();
        }
        captures.push_back(capture);
    }

    /// The operation that reached FP5 on `pool_id` with exactly this lease identity.
    pub(crate) fn captured(pool_id: &str, op_id: &str, op_fence: u64) -> Option<Capture> {
        CAPTURES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .rev()
            .find(|capture| {
                capture.pool_id == pool_id
                    && capture.lease.op_id == op_id
                    && capture.lease.op_fence == op_fence
            })
            .cloned()
    }
}

/// Hold at `point` while a qualification arm names one of `selectors`.
/// `holder` identifies the held operation in its arrival report. Returns the
/// hold id the arrival report names, when an arm held the operation.
#[cfg(feature = "qualification-hooks")]
pub(crate) async fn reach(
    point: WarmPoolPoint,
    selectors: &[&str],
    holder: WarmPoolHolder<'_>,
) -> Option<u64> {
    cma_qualification::warm_pool::global()
        .reach(point, selectors, holder)
        .await
}

/// Default builds never hold.
#[cfg(not(feature = "qualification-hooks"))]
pub(crate) async fn reach(
    _point: WarmPoolPoint,
    _selectors: &[&str],
    _holder: WarmPoolHolder<'_>,
) -> Option<u64> {
    None
}

/// FP1: hold after Txn-1 committed. While held, a qualification client may ask
/// the operation to re-drive Txn-1, which must replay without a second claim.
#[cfg(feature = "qualification-hooks")]
pub(crate) async fn after_txn1(
    store: &dyn WarmPoolV2Store,
    input: &Op1BClaimGuardInput,
    selectors: &[&str],
    holder: WarmPoolHolder<'_>,
) {
    let replay = Txn1Replay { store, input };
    cma_qualification::warm_pool::global()
        .reach_replayable(
            WarmPoolPoint::ClaimAfterTxn1,
            selectors,
            holder,
            Some(&replay),
        )
        .await;
}

/// Default builds never hold.
#[cfg(not(feature = "qualification-hooks"))]
pub(crate) async fn after_txn1(
    _store: &dyn WarmPoolV2Store,
    _input: &Op1BClaimGuardInput,
    _selectors: &[&str],
    _holder: WarmPoolHolder<'_>,
) {
}

/// Txn-1 of the held operation, re-driven with its original input.
#[cfg(feature = "qualification-hooks")]
struct Txn1Replay<'a> {
    store: &'a dyn WarmPoolV2Store,
    input: &'a Op1BClaimGuardInput,
}

#[cfg(feature = "qualification-hooks")]
impl cma_qualification::warm_pool::Replay for Txn1Replay<'_> {
    fn replay(&self) -> cma_qualification::warm_pool::ReplayFuture<'_> {
        Box::pin(async move {
            self.store
                .tx_select_pool_and_guard_claim(self.input)
                .await
                .is_ok()
        })
    }
}

/// The selector a lane promotion is armed by.
pub(crate) fn lane_selector(lane: WarmPoolLane) -> String {
    format!("lane:{}", lane.as_str())
}

/// The extra selector a staged lane candidate's reconcile is armed by.
pub(crate) fn candidate_selector(record: &PoolTargetRecord) -> Option<String> {
    let target = &record.target;
    (target.mode == WarmPoolMode::LaneDefault && target.status == WarmPoolStatus::Preparing)
        .then(|| format!("candidate:{}", target.lane().as_str()))
}
