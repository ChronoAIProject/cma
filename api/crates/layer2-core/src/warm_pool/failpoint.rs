//! Named Warm Pool v2 qualification boundaries.
//!
//! A qualification build may hold one operation at one of these boundaries to
//! prove crash and race recovery. Default builds never hold.

/// One boundary in the claim, cleanup, reconcile or lane release path.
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
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|point| point.as_str() == name)
    }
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
