verus! {
pub open spec fn point_label(point: WarmPoolPoint, label: &str) -> bool {
    &&& (point is ClaimAfterTxn1) == (label@ == "wp.claim.after_txn1"@)
    &&& (point is ClaimAfterClaimCreate) == (label@ == "wp.claim.after_claim_create"@)
    &&& (point is AdoptBeforeTxn2) == (label@ == "wp.adopt.before_txn2"@)
    &&& (point is CleanupBeforeSettle) == (label@ == "wp.cleanup.before_settle"@)
    &&& (point is ReconcileBeforeProviderWrite) == (label@ == "wp.reconcile.before_provider_write"@)
    &&& (point is LaneBeforePromote) == (label@ == "wp.lane.before_promote"@)
}
pub open spec fn point_parse(name: &str, result: Option<WarmPoolPoint>) -> bool {
    match result {
        Some(point) => point_label(point,name),
        None => !(point_label(WarmPoolPoint::ClaimAfterTxn1,name)
            || point_label(WarmPoolPoint::ClaimAfterClaimCreate,name)
            || point_label(WarmPoolPoint::AdoptBeforeTxn2,name)
            || point_label(WarmPoolPoint::CleanupBeforeSettle,name)
            || point_label(WarmPoolPoint::ReconcileBeforeProviderWrite,name)
            || point_label(WarmPoolPoint::LaneBeforePromote,name)),
    }
}
}
