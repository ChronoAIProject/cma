//! Warm Pool v2 qualification failpoints (FP1–FP6).
//!
//! Each boundary offers the identities an operator may arm it by: the claim key,
//! Sandbox id and (qualification builds) Sandbox name for a claim, the pool id
//! (or `candidate:<lane>` for a staged lane candidate) for a reconcile, and
//! `lane:<lane>` for a promotion. FP2 sits in Layer 3 and is observed through
//! the qualification control socket (`qual_ctl`). Only a `qualification-hooks`
//! build consults the arm registry; default builds never hold.
use layer2_core::warm_pool::{
    WarmPoolHolder, WarmPoolLane, WarmPoolMode, WarmPoolPoint, WarmPoolStatus,
};

use super::ports::PoolTargetRecord;
use crate::store::warm_pools_v2::{Op1BClaimGuardInput, WarmPoolV2Store};

/// Hold at `point` while a qualification arm names one of `selectors`.
/// `holder` identifies the held operation in its arrival report.
#[cfg(feature = "qualification-hooks")]
pub(crate) async fn reach(point: WarmPoolPoint, selectors: &[&str], holder: WarmPoolHolder<'_>) {
    cma_qualification::warm_pool::global()
        .reach(point, selectors, holder)
        .await;
}

/// Default builds never hold.
#[cfg(not(feature = "qualification-hooks"))]
pub(crate) async fn reach(_point: WarmPoolPoint, _selectors: &[&str], _holder: WarmPoolHolder<'_>) {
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
