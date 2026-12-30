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
