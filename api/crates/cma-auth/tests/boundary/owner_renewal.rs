use cma_auth::auth::owner_renewal_rules::{
    approval_bearer_route, may_renew_approved_scope, renewal_scope_covers, ApprovalBearerRoute,
};

#[test]
fn owner_approval_expiry_is_exclusive() {
    use ApprovalBearerRoute::{Boundary, Expired, Live, Ordinary, Refused};
    let api = Some(b"owner-api:fixture".as_slice());
    for (now, expected) in [(1_799, Live), (1_800, Boundary), (1_801, Expired)] {
        assert_eq!(
            approval_bearer_route(api, Some(1_800), now, 1, 1, false, false),
            expected
        );
    }
    assert_eq!(
        approval_bearer_route(api, None, 1_801, 1, 1, false, false),
        Refused
    );
    assert_eq!(
        approval_bearer_route(api, Some(1_800), 1_801, 2, 1, false, false),
        Refused
    );
    assert_eq!(
        approval_bearer_route(api, Some(1_800), 1_801, 1, 1, true, false),
        Refused
    );
    assert_eq!(
        approval_bearer_route(api, Some(1_800), 1_801, 1, 1, false, true),
        Refused
    );
    assert_eq!(
        approval_bearer_route(Some(b"api:fixture"), Some(1_800), 1_801, 1, 1, false, false),
        Refused
    );
    assert_eq!(
        approval_bearer_route(Some(b"personal:fixture"), None, 1_801, 1, 1, false, false),
        Ordinary
    );
    assert_eq!(
        approval_bearer_route(None, None, 1_801, 1, 1, false, false),
        Ordinary
    );
}

#[test]
fn owner_renewal_authority_is_bound_to_current_account_and_consent() {
    let epoch = 1_800_000;
    let recorded = Some(Some(42));
    let widened = Some((42, 1_800_001));
    assert!(may_renew_approved_scope(
        epoch, true, None, recorded, widened
    ));
    assert!(!may_renew_approved_scope(
        epoch,
        true,
        None,
        recorded,
        Some((43, 1_700_000))
    ));
    assert!(!may_renew_approved_scope(
        epoch,
        true,
        Some(epoch),
        recorded,
        widened
    ));
    assert!(!may_renew_approved_scope(
        epoch, false, None, recorded, widened
    ));
    assert!(!may_renew_approved_scope(epoch, true, None, recorded, None));
    assert!(!may_renew_approved_scope(
        epoch,
        true,
        None,
        Some(None),
        Some((42, 1))
    ));
    assert!(may_renew_approved_scope(
        epoch,
        true,
        Some(epoch - 1),
        None,
        Some((42, epoch as u64))
    ));
    assert!(!may_renew_approved_scope(epoch, true, None, None, widened));
    assert!(!may_renew_approved_scope(
        0,
        true,
        None,
        None,
        Some((42, 0))
    ));
}

#[test]
fn owner_renewal_grants_cover_every_requested_service() {
    let required = ["service-a".to_owned(), "service-b".to_owned()];
    let coverage = [
        "service-b".to_owned(),
        "service-other".to_owned(),
        "service-a".to_owned(),
    ];
    let partial = ["service-a".to_owned(), "service-b-replacement".to_owned()];
    assert!(renewal_scope_covers(false, &required, &coverage));
    assert!(!renewal_scope_covers(false, &required, &partial));
    assert!(!renewal_scope_covers(false, &required, &[]));
    assert!(renewal_scope_covers(true, &required, &[]));
}

#[test]
fn hold_matches_only_its_original_generation_and_scope() {
    use cma_auth::auth::owner_renewal_rules::renewal_scope_matches;
    assert!(renewal_scope_matches((4, 2), (4, 2)));
    assert!(!renewal_scope_matches((4, 2), (5, 2)));
    assert!(!renewal_scope_matches((4, 2), (4, 3)));
}

#[test]
fn an_owner_wake_invalidates_an_earlier_retry_claim() {
    use cma_auth::auth::owner_renewal_rules::renewal_wake_is_current;
    assert!(renewal_wake_is_current(0, 0));
    assert!(!renewal_wake_is_current(0, 1));
    assert!(renewal_wake_is_current(121, 121));
}

#[test]
fn renewal_notice_has_a_seven_day_boundary_and_scope_override() {
    use cma_auth::auth::owner_renewal_rules::renewal_notice_due;
    assert!(!renewal_notice_due(true, false, Some(604_801), 0));
    assert!(renewal_notice_due(true, false, Some(604_801), 1));
    assert!(renewal_notice_due(true, true, Some(604_801), 0));
    assert!(!renewal_notice_due(false, true, Some(604_801), 1));
    assert!(!renewal_notice_due(true, false, None, 1));
    assert!(renewal_notice_due(true, true, None, 1));
}

#[test]
fn hold_delays_grow_and_notification_is_emitted_once() {
    use cma_auth::auth::owner_renewal_rules::{next_renewal_hold, RenewalHold};
    assert_eq!(
        next_renewal_hold(None, false, 10),
        RenewalHold {
            failures: 1,
            retry_at_ms: 60_010,
            notice: false,
            append_notice: false
        }
    );
    assert_eq!(
        next_renewal_hold(Some((1, false)), true, 20),
        RenewalHold {
            failures: 2,
            retry_at_ms: 120_020,
            notice: true,
            append_notice: true
        }
    );
    assert_eq!(
        next_renewal_hold(Some((2, true)), false, 30).retry_at_ms,
        300_030
    );
    assert_eq!(
        next_renewal_hold(Some((3, true)), true, 40),
        RenewalHold {
            failures: 4,
            retry_at_ms: 900_040,
            notice: true,
            append_notice: false
        }
    );
    assert_eq!(
        next_renewal_hold(Some((i64::MAX, true)), true, i64::MAX).retry_at_ms,
        i64::MAX
    );
}
