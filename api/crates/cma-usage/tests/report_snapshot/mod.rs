use cma_usage::report_snapshot::{
    initial_lifetime, initial_namespace, projection_head, ready_job, retained_lifetime,
    retained_namespace, snapshot_count_bounds, snapshot_generation_matches, snapshot_recheck,
    ReadyJob, ReadyState, RetainedNamespace, RetirementDeadline, SnapshotError, SnapshotKind,
    SnapshotVersion,
};

#[test]
fn report_snapshot_preserves_lifetime_precedence() {
    use RetirementDeadline::{Absent, At, Invalid};
    assert!(initial_lifetime(20, 19, At(30), 29).is_ok());
    assert!(matches!(
        initial_lifetime(20, 19, At(30), 30),
        Err(SnapshotError::Expired)
    ));
    assert!(matches!(
        initial_lifetime(20, 20, Invalid, 20),
        Err(SnapshotError::Unavailable)
    ));
    assert!(matches!(
        retained_lifetime(false, 20, 20, Invalid),
        Err(SnapshotError::Expired)
    ));
    assert!(matches!(
        retained_lifetime(true, 20, 19, Invalid),
        Err(SnapshotError::Expired)
    ));
    assert!(matches!(
        retained_lifetime(false, 20, 19, Invalid),
        Err(SnapshotError::Unavailable)
    ));
    assert!(retained_lifetime(false, 20, 19, Absent).is_ok());
}

#[test]
fn report_snapshot_requires_exact_retained_authority() {
    let mut view = ReadyJob {
        state: ReadyState::ViewReady,
        lease_until: Some(0),
        generation: Some(3),
        logical_expires_at: Some(30),
        retain_until: Some(Some(30)),
    };
    assert!(ready_job(&view, true, true, 30));
    assert!(matches!(
        retained_namespace(SnapshotKind::Retained, &view, true),
        Ok(RetainedNamespace::CompareRecord)
    ));
    assert!(initial_namespace(
        SnapshotKind::Retained,
        true,
        RetirementDeadline::At(29)
    ));
    assert!(!initial_namespace(
        SnapshotKind::Retained,
        true,
        RetirementDeadline::Absent
    ));
    view.retain_until = Some(None);
    let ready = ready_job(&view, true, true, 30);
    assert!(!ready);
    assert!(matches!(
        retained_namespace(SnapshotKind::Retained, &view, ready),
        Err(SnapshotError::Unavailable)
    ));
    let ordinary = ReadyJob {
        state: ReadyState::Ready,
        lease_until: Some(5),
        generation: None,
        logical_expires_at: None,
        retain_until: None,
    };
    assert!(matches!(
        retained_namespace(SnapshotKind::Ordinary, &ordinary, false),
        Ok(RetainedNamespace::Ordinary)
    ));
    assert!(!initial_namespace(
        SnapshotKind::Ordinary,
        false,
        RetirementDeadline::Absent
    ));

    assert!(matches!(snapshot_count_bounds(2, 2, 6), Ok((3, 7))));
    assert!(matches!(snapshot_count_bounds(2, 2, 8), Ok((3, 9))));
    assert!(snapshot_count_bounds(2, 2, 5).is_err());
    assert!(snapshot_count_bounds(0, -1, 3).is_err());
    assert!(snapshot_count_bounds(1, 1, i64::MAX).is_err());
    assert!(snapshot_count_bounds(i64::MAX as u64, i64::MAX, i64::MAX).is_err());
    assert!(matches!(
        projection_head(None, None, false, false),
        Ok(None)
    ));
    assert!(matches!(
        projection_head(Some(Some(3)), Some(3), true, false),
        Ok(Some(3))
    ));
    assert!(projection_head(Some(None), Some(3), true, false).is_err());
    assert!(projection_head(Some(Some(2)), Some(3), true, false).is_err());
    assert!(projection_head(Some(Some(3)), Some(3), false, false).is_err());
    assert!(projection_head(Some(Some(3)), Some(3), true, true).is_err());

    let before = SnapshotVersion {
        generation: Some(3),
        rows: Some(2),
        charts: Some(6),
    };
    let after = SnapshotVersion {
        generation: Some(3),
        rows: Some(2),
        charts: Some(8),
    };
    assert!(snapshot_recheck(&before, &before));
    assert!(!snapshot_recheck(&before, &after));
    assert!(snapshot_generation_matches(
        before.generation,
        after.generation
    ));
    assert!(!snapshot_generation_matches(before.generation, Some(4)));
}
