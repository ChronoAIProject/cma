use cma_conversation_service::live_attachment_rules::*;

#[test]
fn successor_requires_the_original_identity_and_new_epoch() {
    let original = ("a", 9, 4);
    let newer = ("a", 10, 4);
    let foreign = successor_admission(original, ("b", 10, 4), Some(true), Some(true));
    let same_epoch = successor_admission(original, original, Some(true), Some(true));
    let other_protocol = successor_admission(original, ("a", 10, 5), Some(true), Some(true));
    let observe_authority = successor_admission(original, newer, None, Some(true));
    let stale_authority = successor_admission(original, newer, Some(false), Some(true));
    let observe_coordinator = successor_admission(original, newer, Some(true), None);
    let not_ready = successor_admission(original, newer, Some(true), Some(false));
    let replace = successor_admission(original, newer, Some(true), Some(true));
    assert_eq!(foreign, SuccessorAdmission::Refuse);
    assert_eq!(same_epoch, SuccessorAdmission::Refuse);
    assert_eq!(other_protocol, SuccessorAdmission::Refuse);
    assert_eq!(observe_authority, SuccessorAdmission::ObserveAuthority);
    assert_eq!(stale_authority, SuccessorAdmission::Refuse);
    assert_eq!(observe_coordinator, SuccessorAdmission::ObserveCoordinator);
    assert_eq!(not_ready, SuccessorAdmission::Refuse);
    assert_eq!(replace, SuccessorAdmission::Replace);
}

#[test]
fn attachment_owner_requires_both_live_observations() {
    let stale = attachment_online(false, Some(true));
    let not_ready = attachment_online(true, Some(false));
    let absent = attachment_online(true, None);
    let ready = attachment_online(true, Some(true));
    assert!(!stale && !not_ready && !absent && ready);
}

#[test]
fn only_a_live_window_allows_revalidation() {
    let missing = attachment_lease_check(None, Some(true), Some(true));
    let equal = attachment_lease_check(Some(0), Some(true), Some(true));
    let need_authority = attachment_lease_check(Some(1), None, Some(true));
    let stale_authority = attachment_lease_check(Some(1), Some(false), Some(true));
    let need_coordinator = attachment_lease_check(Some(1), Some(true), None);
    let not_ready = attachment_lease_check(Some(1), Some(true), Some(false));
    let confirmed = attachment_lease_check(Some(1), Some(true), Some(true));
    assert_eq!(missing, AttachmentLeaseCheck::Refuse);
    assert_eq!(equal, AttachmentLeaseCheck::Refuse);
    assert_eq!(need_authority, AttachmentLeaseCheck::ObserveAuthority);
    assert_eq!(stale_authority, AttachmentLeaseCheck::Refuse);
    assert_eq!(need_coordinator, AttachmentLeaseCheck::ObserveCoordinator);
    assert_eq!(not_ready, AttachmentLeaseCheck::Refuse);
    assert_eq!(confirmed, AttachmentLeaseCheck::Confirm);
}
