//! Named Warm Pool v2 qualification boundaries.
//!
//! A qualification build may hold one operation at one of these boundaries to
//! prove crash and race recovery. Default builds never hold.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("failpoint_spec.rs");

/// One boundary in the claim, cleanup, reconcile or lane release path.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WarmPoolPoint {
    /// FP1: Txn-1 committed the claim lease; the provider Claim is not created yet.
    ClaimAfterTxn1,
    /// FP2: the provider Claim exists and is verified; adoption has not started.
    ClaimAfterClaimCreate,
    /// FP3: the runtime is adopted; Txn-2 has not committed or detached it yet.
    AdoptBeforeTxn2,
    /// FP4: the aborted claim is proven absent; its settlement has not committed.
    CleanupBeforeSettle,
    /// FP5: the pool operation lease is held; the provider write has not started.
    ReconcileBeforeProviderWrite,
    /// FP6: the lane candidate is ready; its promotion has not committed.
    LaneBeforePromote,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl WarmPoolPoint {
    pub const ALL: [Self; 6] = [
        Self::ClaimAfterTxn1,
        Self::ClaimAfterClaimCreate,
        Self::AdoptBeforeTxn2,
        Self::CleanupBeforeSettle,
        Self::ReconcileBeforeProviderWrite,
        Self::LaneBeforePromote,
    ];

    /// Stable name a qualification control client arms.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures point_label(self, r)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClaimAfterTxn1 => "wp.claim.after_txn1",
            Self::ClaimAfterClaimCreate => "wp.claim.after_claim_create",
            Self::AdoptBeforeTxn2 => "wp.adopt.before_txn2",
            Self::CleanupBeforeSettle => "wp.cleanup.before_settle",
            Self::ReconcileBeforeProviderWrite => "wp.reconcile.before_provider_write",
            Self::LaneBeforePromote => "wp.lane.before_promote",
        }
    }

    /// The boundary a control client named; unknown names are refused.
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures point_parse(name, r)))]
    pub fn parse(name: &str) -> Option<Self> {
        let points = Self::ALL;
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= 6,
                points@[0] is ClaimAfterTxn1 && points@[1] is ClaimAfterClaimCreate,
                points@[2] is AdoptBeforeTxn2 && points@[3] is CleanupBeforeSettle,
                points@[4] is ReconcileBeforeProviderWrite && points@[5] is LaneBeforePromote,
                forall |i: int| 0 <= i < index ==> !point_label(#[trigger] points@[i], name),
            decreases 6 - index,
        ))]
        while index < points.len() {
            let point = points[index];
            if point.as_str() == name {
                return Some(point);
            }
            index += 1;
        }
        None
    }
}

/// The operation held at a boundary, as its arrival reports it so a
/// qualification client can join the hold to its durable claim, lease and debt.
/// Each field is the operation's own record; `None` where the boundary has none.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WarmPoolHolder<'a> {
    /// The operation that admitted the work, unchanged across takeovers.
    pub op_id: Option<&'a str>,
    /// The fence that admitted it, as its claim lease and debt record it.
    pub op_fence: Option<u64>,
    /// The provider Claim name its claim lease records.
    pub claim_name: Option<&'a str>,
    /// The verified provider Claim's UID, once the Claim exists.
    pub claim_uid: Option<&'a str>,
    pub sandbox_id: Option<&'a str>,
    pub pool_id: Option<&'a str>,
}

#[cfg(test)]
mod tests {
    use super::WarmPoolPoint;

    #[test]
    fn every_boundary_has_one_stable_name_and_unknown_names_are_refused() {
        let names: Vec<&str> = WarmPoolPoint::ALL
            .into_iter()
            .map(WarmPoolPoint::as_str)
            .collect();
        assert_eq!(
            names,
            [
                "wp.claim.after_txn1",
                "wp.claim.after_claim_create",
                "wp.adopt.before_txn2",
                "wp.cleanup.before_settle",
                "wp.reconcile.before_provider_write",
                "wp.lane.before_promote",
            ]
        );
        for point in WarmPoolPoint::ALL {
            assert_eq!(WarmPoolPoint::parse(point.as_str()), Some(point));
        }
        assert_eq!(WarmPoolPoint::parse("wp.claim.after_claim"), None);
        assert_eq!(WarmPoolPoint::parse(""), None);
    }
}
