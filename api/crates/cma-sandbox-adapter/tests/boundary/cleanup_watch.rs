use cma_sandbox_adapter::{
    cleanup_member_action, cleanup_member_owned, direct_pod_absence_version,
    direct_pod_disposition, inventory_claim_record, inventory_identity_count_allowed,
    inventory_page_progress, inventory_page_token, inventory_page_version, CleanupMemberAction,
    DirectPodDisposition, InventoryClaimRecord, InventoryPageRefusal, NativeOwnerReference,
    ObservedCleanupMember,
};

#[test]
fn claim_inventory_reads_only_bounded_owned_records() {
    let maximum = "x".repeat(131_072);
    let oversized = "x".repeat(131_073);
    assert!(matches!(
        inventory_claim_record(Some("mine"), "mine", Some(&maximum)),
        InventoryClaimRecord::Decode(record) if record == maximum,
    ));
    assert!(matches!(
        inventory_claim_record(Some("mine"), "mine", Some(&oversized)),
        InventoryClaimRecord::Missing,
    ));
    assert!(matches!(
        inventory_claim_record(Some("foreign"), "mine", Some(&maximum)),
        InventoryClaimRecord::Foreign,
    ));
}

#[test]
fn claim_inventory_keeps_its_checkpoint_after_page_refusal() {
    assert!(matches!(
        inventory_page_version(Some("500"), Some("500")),
        Ok("500")
    ));
    assert!(matches!(
        inventory_page_version(Some("500"), Some("501")),
        Err(InventoryPageRefusal::ChangedVersion)
    ));
    assert!(matches!(
        inventory_page_version(Some("500"), Some("")),
        Err(InventoryPageRefusal::MissingVersion)
    ));
    let token = "x".repeat(16_384);
    assert!(matches!(inventory_page_token(Some(&token)), Ok(Some(observed)) if observed == token));
    assert!(matches!(
        inventory_page_token(Some(&"x".repeat(16_385))),
        Err(InventoryPageRefusal::DidNotAdvance)
    ));
    assert!(matches!(inventory_page_token(Some("")), Ok(None)));
    let retained = ["page-1".to_owned()];
    assert!(matches!(
        inventory_page_progress(&retained, "page-1", 100),
        Err(InventoryPageRefusal::DidNotAdvance)
    ));
    assert!(matches!(
        inventory_page_progress(&retained, "page-2", 100),
        Err(InventoryPageRefusal::PageBound)
    ));
    assert!(inventory_page_progress(&retained, "page-2", 99).is_ok());
}

#[test]
fn claim_inventory_preserves_identity_limit_and_checkpoint() {
    assert!(inventory_identity_count_allowed(10_000));
    assert!(!inventory_identity_count_allowed(10_001));
}

#[test]
fn cleanup_plan_keeps_original_member_and_storage_authority() {
    let owner = || NativeOwnerReference {
        api_version: "extensions.agents.x-k8s.io/v1beta1",
        kind: "SandboxClaim",
        name: "claim-one",
        uid: "claim-uid",
        controller: Some(true),
    };
    let exact = [owner()];
    let two = [owner(), owner()];
    fn observed<'a>(owners: &'a [NativeOwnerReference<'a>]) -> ObservedCleanupMember<'a> {
        ObservedCleanupMember {
            namespace: Some("test"),
            resource: Some(("agents.x-k8s.io/v1beta1", "Sandbox")),
            name: "member-one",
            uid: Some("member-uid"),
            resource_version: Some("19"),
            owners,
        }
    }
    assert!(cleanup_member_owned(
        observed(&exact),
        "test",
        "claim-one",
        "claim-uid"
    ));
    assert!(!cleanup_member_owned(
        observed(&exact),
        "test",
        "claim-one",
        "changed"
    ));
    assert!(!cleanup_member_owned(
        observed(&two),
        "test",
        "claim-one",
        "claim-uid"
    ));
}

#[test]
fn cleanup_reread_fences_member_delete() {
    assert!(matches!(
        cleanup_member_action(Some("changed"), "member", Some(&1)),
        CleanupMemberAction::Replaced
    ));
    assert!(matches!(
        cleanup_member_action(Some("member"), "member", Some(&1)),
        CleanupMemberAction::AlreadyTerminating
    ));
    assert!(matches!(
        cleanup_member_action::<i32>(Some("member"), "member", None),
        CleanupMemberAction::Delete
    ));
}

#[test]
fn retirement_receipt_requires_direct_pod_absence() {
    let owners = ["other", "member"];
    assert!(matches!(
        direct_pod_disposition(
            Some("foreign"),
            "test",
            Some("old"),
            Some("old"),
            &owners,
            "member"
        ),
        DirectPodDisposition::OutsideNamespace
    ));
    assert!(matches!(
        direct_pod_disposition(
            Some("test"),
            "test",
            Some("old"),
            Some("old"),
            &owners,
            "member"
        ),
        DirectPodDisposition::Captured
    ));
    assert!(matches!(
        direct_pod_disposition(
            Some("test"),
            "test",
            Some("new"),
            Some("old"),
            &owners,
            "member"
        ),
        DirectPodDisposition::MemberOwned
    ));
    assert!(matches!(
        direct_pod_disposition(Some("test"), "test", None, None, &owners[..1], "member"),
        DirectPodDisposition::Unrelated
    ));
    assert_eq!(direct_pod_absence_version(None), "absent-get");
    assert_eq!(direct_pod_absence_version(Some("0")), "absent-get");
    assert_eq!(direct_pod_absence_version(Some("00")), "00");
}
