use cma_sandbox_ops::worker::lifecycle::{
    image_update_admission::ImageUpdateLeg::{Rollback, Target},
    image_update_reopen::{
        image_reopen_authority, image_reopen_deadline, image_reopen_publication_allowed,
    },
    reopen_rules::ReopenAttempt::{Revive, UpdateRollback, UpdateTarget},
};

#[test]
fn reopen_receipt_must_match_the_publication_leg() {
    for (leg, attempt, allowed) in [
        (Target, UpdateTarget, true),
        (Rollback, UpdateTarget, false),
        (Target, Revive, false),
        (Rollback, Revive, false),
    ] {
        assert_eq!(image_reopen_publication_allowed(leg, attempt), allowed);
    }
    for deadline_at_ms in [i64::MIN, 0, i64::MAX] {
        let attempt = UpdateRollback { deadline_at_ms };
        assert!(image_reopen_publication_allowed(Rollback, attempt));
        assert!(!image_reopen_publication_allowed(Target, attempt));
    }
}

#[test]
fn only_the_current_credential_can_reopen() {
    assert_eq!(
        image_reopen_authority(Some("current"), false),
        Some("current")
    );
    assert_eq!(image_reopen_authority(Some("current"), true), None);
    assert_eq!(image_reopen_authority::<&str>(None, false), None);
}

#[test]
fn image_custody_preserves_material_and_only_retries_unavailability() {
    use cma_sandbox_ops::credential_material::CredentialCustodyError;
    use cma_sandbox_ops::worker::lifecycle::{
        image_update_admission::ImageUpdateRefusal,
        image_update_reopen::image_reopen_custody_material,
    };

    let material = String::from("custodied material");
    let allocation = material.as_ptr();
    let accepted = image_reopen_custody_material(Ok(Some(material))).unwrap();
    assert_eq!(accepted.as_ptr(), allocation);
    assert_eq!(accepted, "custodied material");
    assert_eq!(
        image_reopen_custody_material::<String>(Err(CredentialCustodyError::Unavailable(
            "read timed out".into()
        ))),
        Err(ImageUpdateRefusal::RetryAfterSeconds(1))
    );
    for refused in [
        Ok(None),
        Err(CredentialCustodyError::Duplicate),
        Err(CredentialCustodyError::Corrupt("invalid row".into())),
    ] {
        assert_eq!(
            image_reopen_custody_material::<String>(refused),
            Err(ImageUpdateRefusal::Fatal)
        );
    }
}

#[test]
fn managed_material_must_cover_the_exact_reopen_leg() {
    for deadline in [7_000, 7_999] {
        assert_eq!(
            image_reopen_deadline(UpdateTarget, deadline, true, Some(7)),
            None
        );
        assert_eq!(
            image_reopen_deadline(UpdateTarget, deadline, true, Some(8)),
            Some(deadline)
        );
    }
    let rollback = UpdateRollback {
        deadline_at_ms: 5_999,
    };
    assert_eq!(
        image_reopen_deadline(rollback, 7_999, true, Some(6)),
        Some(5_999)
    );
    assert_eq!(
        image_reopen_deadline(UpdateTarget, 7_999, true, Some(6)),
        None
    );
    assert_eq!(image_reopen_deadline(UpdateTarget, 7_999, true, None), None);
    assert_eq!(
        image_reopen_deadline(UpdateTarget, -1, true, Some(u64::MAX)),
        None
    );
    assert_eq!(
        image_reopen_deadline(UpdateTarget, -1, false, None),
        Some(-1)
    );
    assert_eq!(image_reopen_deadline(Revive, 7_999, false, None), None);
}

#[test]
fn only_the_same_live_or_renewed_lease_can_reopen() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_ops::worker::lifecycle::image_update_reopen::image_reopen_live_custody;

    let earlier = ActiveOpLease::successor(
        None,
        "image-update".into(),
        MajorOpKind::UpdateSandboxImage,
        "member".into(),
        1_000,
    )
    .unwrap();
    let extended = earlier.renew(2_000).unwrap();
    assert_eq!(
        image_reopen_live_custody(&earlier, Some(extended.clone()), 6_999),
        Some(extended.clone())
    );
    assert_eq!(
        image_reopen_live_custody(&earlier, Some(extended.clone()), 7_000),
        None
    );
    assert_eq!(
        image_reopen_live_custody(&earlier, Some(earlier.clone()), 5_999),
        Some(earlier.clone())
    );
    assert_eq!(
        image_reopen_live_custody(&extended, Some(earlier.clone()), 5_999),
        None
    );
    let mut foreign = extended;
    foreign.owner_member = "different-member".into();
    assert_eq!(
        image_reopen_live_custody(&earlier, Some(foreign), 5_999),
        None
    );
    assert_eq!(image_reopen_live_custody(&earlier, None, 5_999), None);
}

#[test]
fn publication_lease_keeps_the_raw_identity_across_either_expiry() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use cma_sandbox_ops::worker::lifecycle::image_update_reopen::image_reopen_publication_lease_matches;

    let original = ActiveOpLease::successor(
        None,
        "image-update".into(),
        MajorOpKind::UpdateSandboxImage,
        "member".into(),
        1_000,
    )
    .unwrap();
    let renewed = original.renew(2_000).unwrap();
    assert!(image_reopen_publication_lease_matches(&original, &original));
    assert!(image_reopen_publication_lease_matches(&original, &renewed));
    assert!(image_reopen_publication_lease_matches(&renewed, &original));

    let mut changed_fence = renewed.clone();
    changed_fence.op_fence += 1;
    let mut changed_owner = renewed.clone();
    changed_owner.owner_member = "other member".into();
    let mut changed_deadline = renewed.clone();
    changed_deadline.deadline_at_ms += 1;
    let mut changed_phase = renewed.clone();
    changed_phase.phase = OpExecPhase::FencingRollback;

    let mut fields = serde_json::to_value(&renewed).unwrap();
    fields["admitted_fence"] = serde_json::Value::from(renewed.op_fence);
    let changed_origin: ActiveOpLease = serde_json::from_value(fields).unwrap();
    assert_eq!(
        changed_origin.originating_fence(),
        renewed.originating_fence()
    );
    for different in [
        changed_fence,
        changed_owner,
        changed_deadline,
        changed_phase,
        changed_origin,
    ] {
        assert!(!image_reopen_publication_lease_matches(
            &original, &different
        ));
        assert!(!image_reopen_publication_lease_matches(
            &different, &original
        ));
    }
}

#[test]
fn publication_claim_preserves_exact_scope_and_lease() {
    use cma_operation_runner::receiver::{ReceiverClaim, ReceiverQuiescence, ReceiverResource};
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_ops::worker::lifecycle::image_update_reopen::image_reopen_publication_claim_matches;

    let original = ActiveOpLease::successor(
        None,
        "image-update".into(),
        MajorOpKind::UpdateSandboxImage,
        "holder".into(),
        1_000,
    )
    .unwrap();
    let renewed = original.renew(2_000).unwrap();
    let mut stolen = renewed.clone();
    stolen.op_fence += 1;
    let claim = ReceiverClaim {
        sandbox: "sandbox",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::Allocation {
            id: "allocation",
            claim: Some(("claim-uid", "10")),
            controller: Some(("controller-uid", "20")),
        },
        lease: &original,
        epoch: 2,
        generation: 7,
        attempt: 1,
    };
    let confirmed = ReceiverClaim {
        lease: &renewed,
        epoch: 9,
        ..claim
    };
    assert!(image_reopen_publication_claim_matches(claim, confirmed));
    assert!(image_reopen_publication_claim_matches(confirmed, claim));
    for different in [
        ReceiverClaim {
            sandbox: "other-sandbox",
            ..confirmed
        },
        ReceiverClaim {
            generation: 8,
            ..confirmed
        },
        ReceiverClaim {
            attempt: 2,
            ..confirmed
        },
        ReceiverClaim {
            resource: ReceiverResource::Agent("foreign"),
            ..confirmed
        },
        ReceiverClaim {
            lease: &stolen,
            ..confirmed
        },
        ReceiverClaim {
            target: ReceiverQuiescence::Allocation {
                id: "allocation",
                claim: Some(("claim-uid", "10")),
                controller: Some(("controller-uid", "21")),
            },
            ..confirmed
        },
    ] {
        assert!(!image_reopen_publication_claim_matches(claim, different));
    }
}

#[test]
fn receiver_requires_installed_restored_and_distinct_boot() {
    use cma_sandbox_ops::worker::lifecycle::image_update_reopen::image_update_boot_ready;

    assert!(image_update_boot_ready(
        Some("boot-original"),
        "boot-replacement",
        true,
        false
    ));
    assert!(image_update_boot_ready(
        None,
        "boot-replacement",
        true,
        false
    ));
    assert!(!image_update_boot_ready(
        Some("boot-original"),
        "boot-original",
        true,
        false
    ));
    assert!(!image_update_boot_ready(
        Some("boot-original"),
        "boot-replacement",
        false,
        false
    ));
    assert!(!image_update_boot_ready(
        Some("boot-original"),
        "boot-replacement",
        true,
        true
    ));
}
