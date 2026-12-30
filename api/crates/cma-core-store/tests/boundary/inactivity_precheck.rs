use cma_core_store::sandbox_storage::inactivity_precheck::rules::{
    fast_ineligible, unpinned_pause, DesktopFence, PauseSnapshot, PauseStatus,
};

#[test]
fn a_pinned_policy_defers_the_precheck() {
    assert!(unpinned_pause(None));
    assert!(!unpinned_pause(Some(0)));
    assert!(!unpinned_pause(Some(u64::MAX)));
}

#[test]
fn distinguishes_keep_alive_from_other_maintenance_evidence() {
    let active = |always_on| PauseSnapshot {
        sandbox_id: "retained",
        status: PauseStatus::Active,
        always_on,
        last_seq: None,
        desktop_fence: DesktopFence::Other,
    };
    assert!(fast_ineligible("retained", None, true, active(Some(true))));
    assert!(!fast_ineligible(
        "retained",
        None,
        true,
        active(Some(false))
    ));
    assert!(!fast_ineligible(
        "retained",
        None,
        false,
        active(Some(true))
    ));
    assert!(!fast_ineligible(
        "retained",
        Some(4),
        true,
        active(Some(true))
    ));
    assert!(!fast_ineligible("another", None, true, active(Some(true))));

    let other = |last_seq, desktop_fence| PauseSnapshot {
        sandbox_id: "retained",
        status: PauseStatus::Other,
        always_on: None,
        last_seq,
        desktop_fence,
    };
    assert!(fast_ineligible(
        "retained",
        None,
        false,
        other(Some(0), DesktopFence::Integer(0))
    ));
    assert!(!fast_ineligible(
        "retained",
        None,
        false,
        other(Some(0), DesktopFence::Integer(-1))
    ));
    assert!(!fast_ineligible(
        "retained",
        None,
        false,
        other(Some(-1), DesktopFence::Absent)
    ));
    assert!(!fast_ineligible(
        "retained",
        None,
        false,
        other(None, DesktopFence::Absent)
    ));
}
