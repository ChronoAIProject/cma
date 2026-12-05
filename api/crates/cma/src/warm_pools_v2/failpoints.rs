//! Warm Pool v2 qualification failpoints (FP1, FP3–FP6).
//!
//! Each boundary offers the identities an operator may arm it by: the claim key
//! or Sandbox id for a claim, the pool id (or `candidate:<lane>` for a staged
//! lane candidate) for a reconcile, and `lane:<lane>` for a promotion. Only a
//! `qualification-hooks` build consults the arm registry; default builds never
//! hold.
use layer2_core::warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolPoint, WarmPoolStatus};

use super::ports::PoolTargetRecord;

/// Hold at `point` while a qualification arm names one of `selectors`.
#[cfg(feature = "qualification-hooks")]
pub(crate) async fn reach(point: WarmPoolPoint, selectors: &[&str], op_fence: Option<u64>) {
    cma_qualification::warm_pool::global()
        .reach(point, selectors, op_fence)
        .await;
}

/// Default builds never hold.
#[cfg(not(feature = "qualification-hooks"))]
pub(crate) async fn reach(_point: WarmPoolPoint, _selectors: &[&str], _op_fence: Option<u64>) {}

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
