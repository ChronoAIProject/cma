use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    sandbox_lifecycle_validation::*,
    status::SandboxStatus,
};

fn lease(kind: MajorOpKind) -> ActiveOpLease {
    ActiveOpLease::successor(None, "original".into(), kind, "member".into(), 100).unwrap()
}

#[test]
fn lifecycle_numbered_custody_keeps_its_route_and_window() {
    use SandboxStatus::*;
    let rotating = lease(MajorOpKind::UpdateSandboxImage);
    let terminal = lease(MajorOpKind::RetireSandbox);
    let rotating_view = rotating.observe();
    let terminal_view = terminal.observe();
    assert!(matches!(
        numbered_lifecycle(Rotating, Some(&rotating_view)),
        Ok(NumberedLifecycle::Required(found)) if std::ptr::eq(found, &rotating_view)
    ));
    assert!(matches!(
        numbered_lifecycle(Rotating, Some(&terminal_view)),
        Err(())
    ));
    assert!(matches!(
        numbered_lifecycle(Paused, Some(&terminal_view)),
        Ok(NumberedLifecycle::Outside(None))
    ));
    assert!(matches!(
        numbered_lifecycle(Paused, Some(&rotating_view)),
        Ok(NumberedLifecycle::Outside(Some(_)))
    ));
    let mut claimed = rotating.observe();
    assert!(numbered_lifecycle_lease(&claimed));
    claimed.origin = claimed.fence + 1;
    assert!(!numbered_lifecycle_lease(&claimed));
    claimed.origin = claimed.fence;
    claimed.id = "original\u{85}x";
    assert!(!numbered_lifecycle_lease(&claimed));
    claimed.id = "original";
    claimed.deadline_ms = 0;
    assert!(!numbered_lifecycle_lease(&claimed));
    let home = Some((false, Some(())));
    assert!(numbered_lifecycle_home::<_, ()>(Rotating, home, None));
    assert!(!numbered_lifecycle_home::<_, ()>(Pausing, home, None));
    assert!(!numbered_lifecycle_home(
        Pausing,
        Some((true, Some(()))),
        Some(&())
    ));
    assert!(numbered_lifecycle_home(Pausing, home, Some(&())));
}

#[test]
fn lifecycle_home_keeps_recovery_and_release_distinct() {
    use SandboxStatus::*;
    let image = lease(MajorOpKind::UpdateSandboxImage);
    let image = image.observe();
    let revive = lease(MajorOpKind::ReviveSandbox);
    let revive = revive.observe();
    let pause = Some(&());
    assert!(lifecycle_recovery_attempt(true, Some(&image)));
    assert!(!lifecycle_recovery_attempt(true, Some(&revive)));
    assert!(lifecycle_recovery_attempt(false, None));
    assert!(!lifecycle_update_failure(Rotating, Some("")));
    assert!(lifecycle_update_failure(Failed, Some("")));
    assert!(lifecycle_update_failure(Rotating, None));
    assert!(lifecycle_home_recovery::<(), (), ()>(
        Paused, None, None, None, None, false
    ));
    assert!(!lifecycle_home_recovery::<_, (), ()>(
        Paused, None, pause, None, None, true
    ));
    assert!(lifecycle_home_recovery::<_, (), ()>(
        Rotating,
        Some(&image),
        pause,
        None,
        None,
        true
    ));
    assert!(lifecycle_home_recovery::<_, _, ()>(
        Reviving,
        Some(&revive),
        pause,
        Some(&()),
        None,
        false
    ));
    assert!(!lifecycle_home_recovery::<_, (), ()>(
        Reviving,
        Some(&revive),
        pause,
        None,
        None,
        true
    ));
    assert!(lifecycle_retained_home::<(), (), (), ()>(
        Failed, None, None, true, None, None
    ));
    assert!(!lifecycle_retained_home::<(), (), _, ()>(
        Failed,
        None,
        None,
        true,
        Some(&()),
        None
    ));
    assert!(!lifecycle_retained_home::<(), (), (), ()>(
        Retired, None, None, false, None, None
    ));
    assert!(lifecycle_retained_home::<(), (), (), ()>(
        Retired, None, None, true, None, None
    ));
    assert!(!lifecycle_retained_home::<_, (), (), ()>(
        Active,
        Some(&()),
        None,
        false,
        None,
        None
    ));
}

#[test]
fn lifecycle_tail_keeps_capture_stamp_and_pause_requirements() {
    use SandboxStatus::*;
    assert!(lifecycle_capture_stamp(1, Some("1970-01-01T00:00:00Z")));
    assert!(!lifecycle_capture_stamp(0, None));
    assert!(!lifecycle_capture_stamp(1, Some("2027-02-29T00:00:00Z")));
    assert!(lifecycle_pause::<(), ()>(Active, None, None, None));
    assert!(!lifecycle_pause::<(), ()>(
        Active,
        Some("notice"),
        None,
        None
    ));
    assert!(!lifecycle_pause::<(), ()>(
        Paused,
        Some("notice"),
        None,
        None
    ));
    assert!(lifecycle_pause::<(), _>(
        Paused,
        Some("notice"),
        None,
        Some(&())
    ));
    assert!(!lifecycle_pause::<(), _>(
        Paused,
        Some("notice\n"),
        None,
        Some(&())
    ));
}
