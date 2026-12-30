verus! {

pub open spec fn point_label(point: WarmPoolPoint) -> &'static str {
    match point {
        WarmPoolPoint::ClaimAfterTxn1 => "wp.claim.after_txn1",
        WarmPoolPoint::ClaimAfterClaimCreate => "wp.claim.after_claim_create",
        WarmPoolPoint::AdoptBeforeTxn2 => "wp.adopt.before_txn2",
        WarmPoolPoint::CleanupBeforeSettle => "wp.cleanup.before_settle",
        WarmPoolPoint::ReconcileBeforeProviderWrite => "wp.reconcile.before_provider_write",
        WarmPoolPoint::LaneBeforePromote => "wp.lane.before_promote",
    }
}

pub open spec fn point_name_rule(point: WarmPoolPoint, name: &str) -> bool {
    name@ == point_label(point)@
}

pub open spec fn point_parse_rule(name: &str, point: Option<WarmPoolPoint>) -> bool {
    use WarmPoolPoint::*;
    &&& (point == Some(ClaimAfterTxn1)) == (name@ == point_label(ClaimAfterTxn1)@)
    &&& (point == Some(ClaimAfterClaimCreate)) == (name@ == point_label(ClaimAfterClaimCreate)@)
    &&& (point == Some(AdoptBeforeTxn2)) == (name@ == point_label(AdoptBeforeTxn2)@)
    &&& (point == Some(CleanupBeforeSettle)) == (name@ == point_label(CleanupBeforeSettle)@)
    &&& (point == Some(ReconcileBeforeProviderWrite)) == (name@ == point_label(ReconcileBeforeProviderWrite)@)
    &&& (point == Some(LaneBeforePromote)) == (name@ == point_label(LaneBeforePromote)@)
    &&& (point is None) == {
        &&& name@ != point_label(ClaimAfterTxn1)@
        &&& name@ != point_label(ClaimAfterClaimCreate)@
        &&& name@ != point_label(AdoptBeforeTxn2)@
        &&& name@ != point_label(CleanupBeforeSettle)@
        &&& name@ != point_label(ReconcileBeforeProviderWrite)@
        &&& name@ != point_label(LaneBeforePromote)@
    }
}

}
