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
