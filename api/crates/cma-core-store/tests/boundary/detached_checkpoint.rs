use cma_core_store::create_rollback::{
    DetachedHomeAuthority,
    detached_checkpoint::{
        cold_checkpoint_matches, detached_capture_matches, detached_checkpoint_matches,
        detached_home_matches,
    },
};
use layer3_adapter::{
    HomeVolumeAttachment, HomeVolumeReceipt,
    agent_sandbox::{NativePoolClaim, NativePoolCleanup, NativePoolHomeOrigin, NativePoolMember},
};

fn detached_fixture() -> (DetachedHomeAuthority, NativePoolCleanup) {
    let mut checkpoint = super::create_terminal_custody::cleanup_fixture();
    let request = checkpoint.request.home.clone();
    let claim = NativePoolClaim {
        request: checkpoint.request.clone(),
        name: "claim-a".into(),
        uid: "claim-uid".into(),
        resource_version: "3".into(),
        sandbox_name: Some("member-a".into()),
    };
    checkpoint.claim = Some(claim.clone());
    checkpoint.members = vec![
        NativePoolMember::new("member-a".into(), "replacement".into(), None),
        NativePoolMember::new(
            "member-a".into(),
            "member-uid".into(),
            Some("member-pvc".into()),
        ),
    ];
    let receipt = HomeVolumeReceipt {
        native_authority: Some(Box::new(NativePoolHomeOrigin::new(
            claim,
            "member-uid".into(),
            "pvc-uid".into(),
        ))),
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference: "home-member-a".into(),
        storage_generation: "pvc-uid".into(),
    };
    let detached = DetachedHomeAuthority {
        claim_name: "claim-a".into(),
        claim_uid: "claim-uid".into(),
        sandbox_name: "member-a".into(),
        sandbox_uid: "member-uid".into(),
        pvc_name: "home-member-a".into(),
        pvc_uid: "pvc-uid".into(),
        pool_id: "pool-a".into(),
        image: "fixture-image".into(),
        home_attachment: HomeVolumeAttachment {
            request,
            receipt: receipt.clone(),
        },
        home_receipt: receipt,
    };
    (detached, checkpoint)
}

#[test]
fn detached_readback_preserves_the_complete_record() {
    let (detached, checkpoint) = detached_fixture();
    let check = |revision, actual: &DetachedHomeAuthority, stored: Option<&NativePoolCleanup>| {
        let expected = revision == 4
            && actual == &detached
            && stored == Some(&checkpoint)
            && checkpoint.members.iter().any(|member| {
                member.name == detached.sandbox_name && member.uid == detached.sandbox_uid
            });
        assert_eq!(
            detached_home_matches(&detached, actual),
            actual == &detached
        );
        assert_eq!(
            detached_home_matches(actual, &detached),
            actual == &detached
        );
        assert_eq!(
            detached_checkpoint_matches(
                4,
                &detached,
                &checkpoint,
                Some((revision, actual, stored))
            ),
            expected,
        );
    };
    check(4, &detached, Some(&checkpoint));
    check(5, &detached, Some(&checkpoint));
    check(4, &detached, None);
    assert!(!detached_checkpoint_matches(
        4,
        &detached,
        &checkpoint,
        None
    ));

    let changes: [fn(&mut DetachedHomeAuthority); 13] = [
        |value: &mut DetachedHomeAuthority| value.claim_name.push('x'),
        |value: &mut DetachedHomeAuthority| value.claim_uid.push('x'),
        |value: &mut DetachedHomeAuthority| value.sandbox_name.push('x'),
        |value: &mut DetachedHomeAuthority| value.sandbox_uid.push('x'),
        |value: &mut DetachedHomeAuthority| value.pvc_name.push('x'),
        |value: &mut DetachedHomeAuthority| value.pvc_uid.push('x'),
        |value: &mut DetachedHomeAuthority| value.pool_id.push('x'),
        |value: &mut DetachedHomeAuthority| value.image.push('x'),
        |value: &mut DetachedHomeAuthority| value.home_attachment.request.policy.capacity_gib += 1,
        |value: &mut DetachedHomeAuthority| {
            value.home_attachment.receipt.storage_generation.push('x')
        },
        |value: &mut DetachedHomeAuthority| value.home_receipt.storage_generation.push('x'),
        |value: &mut DetachedHomeAuthority| value.home_receipt.native_authority = None,
        |value: &mut DetachedHomeAuthority| {
            value
                .home_attachment
                .receipt
                .native_authority
                .as_mut()
                .unwrap()
                .claim
                .request
                .runtime_generation += 1;
        },
    ];
    for change in changes {
        let mut changed = detached.clone();
        change(&mut changed);
        check(4, &changed, Some(&checkpoint));
    }

    let mut reordered = checkpoint.clone();
    reordered.members.swap(0, 1);
    check(4, &detached, Some(&reordered));
    let mut wrong_member = checkpoint.clone();
    wrong_member.members.pop();
    assert!(!detached_checkpoint_matches(
        4,
        &detached,
        &wrong_member,
        Some((4, &detached, Some(&wrong_member))),
    ));
}

#[test]
fn detached_capture_requires_the_receipt_claim_and_bound_member() {
    let (detached, checkpoint) = detached_fixture();
    assert!(detached_capture_matches(4, 4, &detached, &checkpoint));
    assert!(!detached_capture_matches(4, 5, &detached, &checkpoint));
    let mut no_origin = detached.clone();
    no_origin.home_receipt.native_authority = None;
    assert!(!detached_capture_matches(4, 4, &no_origin, &checkpoint));
    let mut wrong = checkpoint.clone();
    wrong.claim = None;
    assert!(!detached_capture_matches(4, 4, &detached, &wrong));
    let mut wrong = checkpoint.clone();
    wrong.claim.as_mut().unwrap().resource_version.push('x');
    assert!(!detached_capture_matches(4, 4, &detached, &wrong));
    let mut wrong = checkpoint.clone();
    wrong.members[1].uid = "same-name-other-uid".into();
    assert!(!detached_capture_matches(4, 4, &detached, &wrong));
    let mut changed_pvc = checkpoint.clone();
    changed_pvc.members[1].pvc_uid = None;
    assert!(detached_capture_matches(4, 4, &detached, &changed_pvc));
}

#[test]
fn cold_provider_checkpoint_preserves_optional_ordered_evidence() {
    let (_, checkpoint) = detached_fixture();
    let mut wrong_request = checkpoint.clone();
    wrong_request.request.runtime_generation += 1;
    let mut wrong_claim = checkpoint.clone();
    wrong_claim
        .claim
        .as_mut()
        .unwrap()
        .request
        .runtime_generation += 1;
    let mut absent_claim = checkpoint.clone();
    absent_claim.claim = None;
    let mut reordered = checkpoint.clone();
    reordered.members.swap(0, 1);
    let mut wrong_pvc = checkpoint.clone();
    wrong_pvc.members[1].pvc_uid = None;
    let mut extra = checkpoint.clone();
    extra.members.push(NativePoolMember::new(
        "tail".into(),
        "tail-uid".into(),
        None,
    ));

    for (proved, stored) in [
        (None, None),
        (Some(&checkpoint), None),
        (None, Some(&checkpoint)),
        (Some(&checkpoint), Some(&checkpoint)),
        (Some(&checkpoint), Some(&wrong_request)),
        (Some(&checkpoint), Some(&wrong_claim)),
        (Some(&checkpoint), Some(&absent_claim)),
        (Some(&checkpoint), Some(&reordered)),
        (Some(&checkpoint), Some(&wrong_pvc)),
        (Some(&checkpoint), Some(&extra)),
    ] {
        assert_eq!(cold_checkpoint_matches(proved, stored), proved == stored);
        assert_eq!(cold_checkpoint_matches(stored, proved), proved == stored);
    }
}
