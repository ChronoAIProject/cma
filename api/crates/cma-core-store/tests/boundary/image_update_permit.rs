use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use layer3_adapter::RuntimeTransitionAction;

#[test]
fn routes_keep_exact_provider_keys_and_bson_fields() {
    use ImageUpdateEffect::*;
    use OpExecPhase::{Executing, FencingRollback};
    use RuntimeTransitionAction::{Resume, Suspend};

    for (effect, action, key, field, phase) in [
        (
            SuspendOriginal,
            Suspend,
            "update.suspend_original",
            "op_image_update_suspend_original",
            Executing,
        ),
        (
            SuspendRollbackSource,
            Suspend,
            "update.rollback_suspend_source",
            "op_image_update_suspend_rollback_source",
            FencingRollback,
        ),
        (
            StartTarget,
            Resume,
            "update.start_target",
            "op_image_update_start_target",
            Executing,
        ),
        (
            SuspendTarget,
            Suspend,
            "update.suspend_target",
            "op_image_update_suspend_target",
            FencingRollback,
        ),
        (
            StartAnchor,
            Resume,
            "update.start_anchor",
            "op_image_update_start_anchor",
            FencingRollback,
        ),
        (
            SuspendAnchor,
            Suspend,
            "update.suspend_anchor",
            "op_image_update_suspend_anchor",
            FencingRollback,
        ),
    ] {
        assert_eq!(effect.action(), action);
        assert_eq!(effect.key(), key);
        assert_eq!(effect.field(), field);
        assert_eq!(effect.route().phase, phase);
    }
}

#[test]
fn rows_require_image_operation_and_rollback_reads_require_launch() {
    use MajorOpKind::{RetireSandbox, UpdateSandboxImage};
    use OpExecPhase::{Executing, FencingRollback};

    let target = ImageUpdateEffect::StartTarget.route();
    assert!(target.row_access_allowed(UpdateSandboxImage, Executing, false));
    assert!(!target.row_access_allowed(UpdateSandboxImage, FencingRollback, false));
    assert!(target.row_access_allowed(UpdateSandboxImage, FencingRollback, true));
    assert!(!target.row_access_allowed(RetireSandbox, FencingRollback, true));
    assert!(!target.rollback_read_allowed(Executing));
    assert!(target.rollback_read_allowed(FencingRollback));
    assert!(ImageUpdateEffect::StartAnchor
        .route()
        .rollback_read_allowed(FencingRollback));
    assert!(!ImageUpdateEffect::SuspendTarget
        .route()
        .rollback_read_allowed(FencingRollback));
}

#[test]
fn deadline_preserves_optional_rollback_cutoff_and_expired_launch_reads() {
    use ImageUpdateEffect::*;

    for effect in [SuspendOriginal, StartTarget] {
        assert_eq!(
            effect.route().enforced_deadline(17, Some(42), false),
            Some(17)
        );
    }
    for effect in [SuspendRollbackSource, SuspendTarget, SuspendAnchor] {
        assert_eq!(effect.route().enforced_deadline(17, Some(42), false), None);
    }
    let anchor = StartAnchor.route();
    assert_eq!(anchor.enforced_deadline(17, Some(42), false), Some(42));
    assert_eq!(anchor.enforced_deadline(17, None, false), None);
    assert_eq!(anchor.enforced_deadline(17, Some(42), true), None);
    assert_eq!(StartTarget.route().enforced_deadline(17, None, true), None);
}

#[test]
fn refresh_tracks_the_original_later_fields_and_quiescence() {
    use ImageUpdateEffect::*;

    let target = SuspendTarget.refresh_fields(true, None).unwrap();
    assert_eq!(target.first, "op_image_update_rollback");
    assert_eq!(target.second, "op_image_update_start_anchor");
    assert!(target.without_later_steps(true, false).is_none());
    assert!(target.without_later_steps(false, true).is_none());
    assert!(target.without_later_steps(true, true).is_none());
    let open = target.without_later_steps(false, false).unwrap();
    assert_eq!((open.first, open.second), (target.first, target.second));
    for effect in [SuspendOriginal, SuspendRollbackSource] {
        let route = effect.refresh_fields(false, Some((false, true))).unwrap();
        assert_eq!(route.first, "op_image_update_start_target");
        assert_eq!(route.second, "op_image_update_start_anchor");
        assert!(effect.refresh_fields(true, Some((false, true))).is_none());
        assert!(effect.refresh_fields(false, Some((true, true))).is_none());
        assert!(effect.refresh_fields(false, Some((false, false))).is_none());
        assert!(effect.refresh_fields(false, None).is_none());
    }
    for effect in [SuspendAnchor, StartAnchor, StartTarget] {
        assert!(effect.refresh_fields(false, Some((false, true))).is_none());
    }
}

#[test]
fn store_replays_reads_and_exact_proposals() {
    use cma_core_store::sandbox_transactions::image_update_permit::replay_stored_permit;

    assert!(replay_stored_permit(None));
    assert!(replay_stored_permit(Some(true)));
    assert!(!replay_stored_permit(Some(false)));
}

#[test]
fn transition_matches_every_field_and_has_the_required_predecessor() {
    use cma_core_store::sandbox_transactions::image_update_permit::{
        transition_predecessor, TransitionIdentity,
    };
    use RuntimeTransitionAction::{Resume, Suspend};

    let launch = TransitionIdentity {
        operation: "op",
        action: Resume,
        runtime: "vm",
        generation: 7,
        uid: "uid",
    };
    let source = String::from("source");
    let accepted = transition_predecessor(launch, launch, "1", Some(&source)).unwrap();
    assert!(std::ptr::eq(accepted.unwrap(), &source));
    for observed in [
        TransitionIdentity {
            operation: "old-op",
            ..launch
        },
        TransitionIdentity {
            action: Suspend,
            ..launch
        },
        TransitionIdentity {
            runtime: "other-vm",
            ..launch
        },
        TransitionIdentity {
            generation: 8,
            ..launch
        },
        TransitionIdentity {
            uid: "other-uid",
            ..launch
        },
    ] {
        assert!(transition_predecessor(launch, observed, "1", Some(&source)).is_err());
    }
    assert!(transition_predecessor(launch, launch, "", Some(&source)).is_err());
    assert!(transition_predecessor::<String>(launch, launch, "1", None).is_err());
    let stop = TransitionIdentity {
        action: Suspend,
        ..launch
    };
    assert!(transition_predecessor(stop, stop, "1", Some(&source)).is_err());
    assert_eq!(
        transition_predecessor::<String>(stop, stop, "1", None),
        Ok(None)
    );
}

#[test]
fn predecessor_retains_home_and_original_or_target_image() {
    use cma_core_store::sandbox_transactions::image_update_permit::{
        predecessor_matches, PredecessorIdentity,
    };

    let expected = PredecessorIdentity {
        uid: "uid",
        version: "1",
        generation: 7,
        home: "home",
    };
    assert!(predecessor_matches(
        expected, expected, "target", 7, "target", "old"
    ));
    assert!(predecessor_matches(
        expected, expected, "old", 8, "target", "old"
    ));
    assert!(!predecessor_matches(
        expected, expected, "old", 7, "target", "old"
    ));
    for observed in [
        PredecessorIdentity {
            uid: "other-uid",
            ..expected
        },
        PredecessorIdentity {
            version: "2",
            ..expected
        },
        PredecessorIdentity {
            generation: 6,
            ..expected
        },
        PredecessorIdentity {
            home: "other-home",
            ..expected
        },
    ] {
        assert!(!predecessor_matches(
            expected, observed, "target", 7, "target", "old"
        ));
    }
}

#[test]
fn generation_source_is_exact_for_all_six_provider_legs() {
    use cma_core_store::sandbox_transactions::image_update_permit::PermitGeneration;
    use ImageUpdateEffect::*;

    for effect in [SuspendOriginal, SuspendRollbackSource, StartTarget] {
        assert!(matches!(
            effect.generation_source(),
            PermitGeneration::Original
        ));
    }
    assert!(matches!(
        SuspendTarget.generation_source(),
        PermitGeneration::Target
    ));
    assert!(matches!(
        StartAnchor.generation_source(),
        PermitGeneration::StoppedTarget
    ));
    assert!(matches!(
        SuspendAnchor.generation_source(),
        PermitGeneration::Anchor
    ));
}

#[test]
fn rollback_reservation_requires_exact_successor_and_positive_deadline() {
    use cma_core_store::sandbox_transactions::image_update_permit::rollback_reservation_valid;

    assert!(rollback_reservation_valid(7, 8, 1));
    assert!(rollback_reservation_valid(u64::MAX - 1, u64::MAX, 1));
    assert!(!rollback_reservation_valid(7, 8, 0));
    assert!(!rollback_reservation_valid(7, 8, -1));
    assert!(!rollback_reservation_valid(7, 7, 1));
    assert!(!rollback_reservation_valid(7, 9, 1));
    assert!(!rollback_reservation_valid(u64::MAX, 0, 1));
}

#[test]
fn target_finality_binds_the_admission_and_closed_launch() {
    use cma_core_store::sandbox_transactions::image_update_permit::{
        target_finality_matches, ImageTargetIdentity,
    };

    let admitted = ImageTargetIdentity {
        operation: "op",
        origin_fence: 4,
        runtime: "vm",
        target_generation: 8,
    };
    assert!(target_finality_matches(admitted, admitted, 7, 7, false));
    assert!(target_finality_matches(admitted, admitted, 8, 7, true));
    assert!(!target_finality_matches(admitted, admitted, 8, 7, false));
    assert!(!target_finality_matches(admitted, admitted, 9, 7, true));
    assert!(target_finality_matches(admitted, admitted, 8, 8, false));
    for different in [
        ImageTargetIdentity {
            operation: "other",
            ..admitted
        },
        ImageTargetIdentity {
            origin_fence: 5,
            ..admitted
        },
        ImageTargetIdentity {
            runtime: "other-vm",
            ..admitted
        },
        ImageTargetIdentity {
            target_generation: 9,
            ..admitted
        },
    ] {
        assert!(!target_finality_matches(admitted, different, 8, 7, true));
    }
}

#[test]
fn target_read_requires_exact_original_image_and_lease_identity() {
    use cma_core_store::sandbox_transactions::image_update_permit::{
        image_target_read_matches, ImageTargetCustody,
    };

    let expected = ImageTargetCustody {
        operation: "op",
        origin_fence: 4,
        generation: 8,
    };
    assert!(image_target_read_matches(
        expected,
        expected,
        "original",
        Some("original")
    ));
    assert!(!image_target_read_matches(
        expected, expected, "original", None
    ));
    assert!(!image_target_read_matches(
        expected,
        expected,
        "original",
        Some("other")
    ));
    for stored in [
        ImageTargetCustody {
            operation: "other",
            ..expected
        },
        ImageTargetCustody {
            generation: 9,
            ..expected
        },
        ImageTargetCustody {
            origin_fence: 5,
            ..expected
        },
    ] {
        assert!(!image_target_read_matches(
            expected,
            stored,
            "original",
            Some("original")
        ));
    }
}

#[test]
fn successor_preserves_the_last_representable_generation() {
    use cma_core_store::sandbox_transactions::image_update_permit::next_rollback_generation;

    assert_eq!(next_rollback_generation(7), Some(8));
    assert_eq!(next_rollback_generation(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(next_rollback_generation(u64::MAX), None);
}

#[test]
fn anchor_window_reserves_cleanup_and_refuses_overflow() {
    use cma_core_store::sandbox_transactions::image_update_permit::anchor_rollback_deadline_ms;

    assert_eq!(
        anchor_rollback_deadline_ms(1_010_000, 1_120_000),
        Some(1_070_000)
    );
    assert_eq!(
        anchor_rollback_deadline_ms(1_080_000, 1_120_000),
        Some(1_105_000)
    );
    assert_eq!(anchor_rollback_deadline_ms(1, 1), Some(1));
    assert_eq!(anchor_rollback_deadline_ms(1, 15_001), Some(1));
    assert_eq!(anchor_rollback_deadline_ms(1, 15_002), Some(2));
    assert_eq!(anchor_rollback_deadline_ms(1, 0), None);
    assert_eq!(anchor_rollback_deadline_ms(-1, 30_000), None);
    assert_eq!(
        anchor_rollback_deadline_ms(i64::MAX - 59_999, i64::MAX),
        None
    );
    assert_eq!(
        anchor_rollback_deadline_ms(i64::MAX - 60_000, i64::MAX),
        Some(i64::MAX - 15_000)
    );
}

#[test]
fn closed_launch_matches_all_six_fields_and_exact_absence() {
    use cma_core_store::sandbox_transactions::image_update_permit::{
        closed_launch_matches, ClosedLaunch, TransitionIdentity,
    };
    use RuntimeTransitionAction::{Resume, Suspend};

    let identity = TransitionIdentity {
        operation: "key",
        action: Resume,
        runtime: "vm",
        generation: 8,
        uid: "uid",
    };
    let launch = ClosedLaunch {
        identity,
        version: "1",
    };
    assert!(closed_launch_matches(None, None));
    assert!(!closed_launch_matches(None, Some(launch)));
    assert!(!closed_launch_matches(Some(launch), None));
    assert!(closed_launch_matches(Some(launch), Some(launch)));
    assert!(!closed_launch_matches(
        Some(launch),
        Some(ClosedLaunch {
            version: "2",
            ..launch
        })
    ));
    for different in [
        TransitionIdentity {
            operation: "other",
            ..identity
        },
        TransitionIdentity {
            action: Suspend,
            ..identity
        },
        TransitionIdentity {
            runtime: "other-vm",
            ..identity
        },
        TransitionIdentity {
            generation: 9,
            ..identity
        },
        TransitionIdentity {
            uid: "other-uid",
            ..identity
        },
    ] {
        assert!(!closed_launch_matches(
            Some(launch),
            Some(ClosedLaunch {
                identity: different,
                ..launch
            })
        ));
    }
}

#[test]
fn rollback_replay_and_park_keep_the_complete_original_reservation() {
    use cma_core_store::sandbox_transactions::image_update_permit::{
        same_rollback_leg, same_target_finality, ImageTargetIdentity, RollbackLeg, TargetFinality,
    };

    let original = TargetFinality {
        target: ImageTargetIdentity {
            operation: "op",
            origin_fence: 4,
            runtime: "vm",
            target_generation: 8,
        },
        suspended_generation: 7,
        launch: None,
    };
    assert!(same_target_finality(original, original));
    let different_stop = TargetFinality {
        suspended_generation: 8,
        ..original
    };
    assert!(!same_target_finality(original, different_stop));

    let leg = RollbackLeg {
        finality: original,
        generation: 9,
        deadline: 50,
    };
    assert!(same_rollback_leg(Some(leg), leg));
    assert!(!same_rollback_leg(None, leg));
    for different in [
        RollbackLeg {
            generation: 10,
            ..leg
        },
        RollbackLeg {
            deadline: 51,
            ..leg
        },
        RollbackLeg {
            finality: different_stop,
            ..leg
        },
    ] {
        assert!(!same_rollback_leg(Some(different), leg));
    }
}

#[test]
fn quiescence_write_keeps_the_original_selector_coordinates() {
    use cma_core_store::sandbox_transactions::image_update_permit::quiescence_write;
    use MajorOpKind::{RetireSandbox, UpdateSandboxImage};
    use OpExecPhase::{Executing, FencingRollback};

    let plan = quiescence_write(
        "sandbox",
        "sandbox",
        UpdateSandboxImage,
        Executing,
        4,
        Some(4),
        7,
    )
    .unwrap();
    assert_eq!(plan.sandbox, "sandbox");
    assert_eq!(plan.write_fence, 7);
    assert_eq!(plan.status, "rotating");
    assert_eq!(plan.phase, Executing);
    assert_eq!(plan.deadline_field, "$op_lease.deadline_at_ms");
    assert!(quiescence_write(
        "sandbox",
        "other",
        UpdateSandboxImage,
        Executing,
        4,
        Some(4),
        7
    )
    .is_none());
    assert!(quiescence_write(
        "sandbox",
        "sandbox",
        RetireSandbox,
        Executing,
        4,
        Some(4),
        7
    )
    .is_none());
    assert!(quiescence_write(
        "sandbox",
        "sandbox",
        UpdateSandboxImage,
        FencingRollback,
        4,
        Some(4),
        7
    )
    .is_none());
    assert!(quiescence_write(
        "sandbox",
        "sandbox",
        UpdateSandboxImage,
        Executing,
        4,
        Some(7),
        7
    )
    .is_none());
    assert!(quiescence_write(
        "sandbox",
        "sandbox",
        UpdateSandboxImage,
        Executing,
        4,
        None,
        7
    )
    .is_none());
}
