use cma_sandbox_ops::outbox_finality_rules::*;

#[test]
fn pool_claim_uid_finality_rule() {
    assert_eq!(
        pool_claim_uid_finality(Some("same"), Some("same")),
        ClaimUidFinality::Confirmed
    );
    assert_eq!(
        pool_claim_uid_finality(Some("same"), Some("other")),
        ClaimUidFinality::Mismatch
    );
    assert_eq!(
        pool_claim_uid_finality(Some("same"), None),
        ClaimUidFinality::Missing
    );
    assert_eq!(
        pool_claim_uid_finality(None, Some("seen")),
        ClaimUidFinality::Confirmed
    );
    assert_eq!(
        pool_claim_uid_finality(None, None),
        ClaimUidFinality::RequireSendFinality
    );
}
#[test]
fn pool_send_finality_rule() {
    assert_eq!(
        pool_send_finality(true, true, true),
        PoolSendFinality::Defer
    );
    assert_eq!(
        pool_send_finality(false, true, true),
        PoolSendFinality::Confirmed
    );
    assert_eq!(
        pool_send_finality(false, false, true),
        PoolSendFinality::Defer
    );
    assert_eq!(
        pool_send_finality(false, false, false),
        PoolSendFinality::CheckUnsentJournal
    );
}
#[test]
fn watch_target_evidence_rule() {
    assert_eq!(
        watch_target_evidence(WatchTarget::Revoked, 0, 1),
        WatchTargetEvidence::Closed
    );
    assert_eq!(
        watch_target_evidence(WatchTarget::Revoked, 0, 0),
        WatchTargetEvidence::MissingRevokedKeys
    );
    assert_eq!(
        watch_target_evidence(WatchTarget::Exhausted, 0, 1),
        WatchTargetEvidence::ExhaustedWithKeys
    );
    assert_eq!(
        watch_target_evidence(WatchTarget::Exhausted, 1, 1),
        WatchTargetEvidence::OutstandingKeys
    );
    assert_eq!(
        watch_target_evidence(WatchTarget::Active, 0, 0),
        WatchTargetEvidence::Open
    );
}
#[test]
fn revoked_watch_time_rule() {
    assert!(revoked_watch_time(1, 10, 10, true));
    assert!(revoked_watch_time(1, 10, 9, false));
    assert!(!revoked_watch_time(1, 10, 9, true));
    assert!(!revoked_watch_time(1, 10, 0, false));
}
#[test]
fn debt_reference_retirement_rule() {
    assert!(debt_reference_retirement(1, 2, false));
    assert!(debt_reference_retirement(2, 2, true));
    assert!(!debt_reference_retirement(2, 2, false));
    assert!(!debt_reference_retirement(3, 2, true));
}
#[test]
fn debt_retry_floor_rule() {
    assert_eq!(debt_retry_floor(-1, 3), 3);
    assert_eq!(debt_retry_floor(5, 3), 5);
    assert_eq!(debt_retry_floor(i64::MIN, i64::MAX), i64::MAX);
}
#[test]
fn home_debt_origin_rule() {
    let original = ("sandbox", "owner", "home-debt");
    assert!(home_debt_origin(original, original));
    assert!(!home_debt_origin(
        original,
        ("foreign", "owner", "home-debt")
    ));
    assert!(!home_debt_origin(
        original,
        ("sandbox", "foreign", "home-debt")
    ));
    assert!(!home_debt_origin(original, ("sandbox", "owner", "foreign")));
}
#[test]
fn home_dispatch_route_rule() {
    assert_eq!(
        home_dispatch_route(2, 2, false),
        HomeDispatchRoute::FailedCreate
    );
    assert_eq!(
        home_dispatch_route(1, 2, true),
        HomeDispatchRoute::Retirement
    );
    assert_eq!(home_dispatch_route(1, 2, false), HomeDispatchRoute::Invalid);
    assert_eq!(home_dispatch_route(3, 2, true), HomeDispatchRoute::Invalid);
}
