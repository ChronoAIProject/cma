use cma_qualification::failpoint::WarmPoolPoint;

#[test]
fn warm_pool_failpoint_names_are_exact() {
    assert_eq!(
        WarmPoolPoint::parse("wp.reconcile.before_provider_write"),
        Some(WarmPoolPoint::ReconcileBeforeProviderWrite)
    );
    assert_eq!(
        WarmPoolPoint::LaneBeforePromote.as_str(),
        "wp.lane.before_promote"
    );
    for miss in [
        "WP.lane.before_promote",
        "wp.lane.before_promote ",
        "wp.lane.before_promote\0",
        "wp.lane.before_promoté",
    ] {
        assert_eq!(WarmPoolPoint::parse(miss), None);
    }
}
