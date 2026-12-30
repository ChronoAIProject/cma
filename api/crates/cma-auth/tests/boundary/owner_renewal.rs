use cma_auth::auth::owner_renewal_rules::{
    approval_bearer_expired, may_renew_approved_scope, renewal_scope_covers,
};

#[test]
fn owner_approval_expiry_is_exclusive() {
    assert!(!approval_bearer_expired(1_800, 1_799));
    assert!(!approval_bearer_expired(1_800, 1_800));
    assert!(approval_bearer_expired(1_800, 1_801));
}

#[test]
fn owner_renewal_authority_is_bound_to_current_account_and_consent() {
    let epoch = 1_800_000;
    assert!(may_renew_approved_scope(epoch, true, None, Some(1_700_000)));
    assert!(may_renew_approved_scope(
        epoch,
        true,
        Some(epoch - 1),
        Some(epoch as u64)
    ));
    assert!(!may_renew_approved_scope(
        epoch,
        false,
        None,
        Some(1_700_000)
    ));
    assert!(!may_renew_approved_scope(epoch, true, None, None));
    assert!(!may_renew_approved_scope(
        epoch,
        true,
        Some(epoch),
        Some(1_700_000)
    ));
    assert!(!may_renew_approved_scope(
        epoch,
        true,
        None,
        Some(1_800_001)
    ));
    assert!(!may_renew_approved_scope(0, true, None, Some(0)));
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
