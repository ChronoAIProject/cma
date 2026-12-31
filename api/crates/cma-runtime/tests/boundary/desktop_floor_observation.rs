use cma_runtime::desktop_floor_observation::*;

#[test]
fn floor_load_step_contract() {
    let directory = floor_load_step(FloorMetadata::Found { directory: true, symlink: false }, 2);
    let linked = floor_load_step(FloorMetadata::Found { directory: true, symlink: true }, 2);
    let missing = floor_load_step(FloorMetadata::Error(2), 2);
    let denied = floor_load_step(FloorMetadata::Error(3), 2);
    assert!(directory == FloorLoadStep::ReadMarker && linked == FloorLoadStep::Refuse && missing == FloorLoadStep::CheckLegacyMarker && denied == FloorLoadStep::Refuse);
}

#[test]
fn absent_floor_legacy_contract() {
    let missing = absent_floor_legacy(FloorMetadata::Error(2), 2);
    let denied = absent_floor_legacy(FloorMetadata::Error(3), 2);
    let file = absent_floor_legacy(FloorMetadata::Found { directory: false, symlink: false }, 2);
    assert!(missing && !denied && !file);
}

#[test]
fn floor_marker_step_contract() {
    let found = floor_marker_step(FloorMetadata::Found { directory: false, symlink: false }, 2);
    let missing = floor_marker_step(FloorMetadata::Error(2), 2);
    let denied = floor_marker_step(FloorMetadata::Error(3), 2);
    assert!(found == FloorMarkerStep::Read && missing == FloorMarkerStep::WriteAndSyncParent && denied == FloorMarkerStep::Refuse);
}

#[test]
fn floor_publish_outcome_contract() {
    let saved = floor_publish_outcome::<u64, u64>(Ok(()), 3);
    let failed = floor_publish_outcome(Err(7u64), 3u64);
    assert!(saved == FloorPublication::Keep && failed == FloorPublication::RemovePending(3u64, 7u64));
}

#[test]
fn floor_state_after_write_contract() {
    let committed = floor_state_after_write::<u64, u64>(Ok(()), 9);
    let failed = floor_state_after_write(Err(2u64), 9u64);
    assert!(committed == FloorStateAfterWrite::Commit { record: 9u64, legacy_closed: true } && failed == FloorStateAfterWrite::Poison);
}

#[test]
fn poison_floor_state_contract() {
    let plan = poison_floor_state::<u64>();
    assert!(plan.poisoned && plan.legacy_closed && plan.deadline.is_none());
}

#[test]
fn desktop_registration_owner_contract() {
    let offered = desktop_registration_owner(Some(7u64));
    let absent = desktop_registration_owner::<u64>(None);
    assert!(offered == Ok(7u64) && absent.is_err());
}

#[test]
fn desktop_control_event_contract() {
    let expired = desktop_control_event::<u64>(DesktopControlEvent::Deadline);
    let wake = desktop_control_event::<u64>(DesktopControlEvent::StateChanged);
    let op = desktop_control_event(DesktopControlEvent::Operation(7u64));
    assert!(expired == DesktopControlStep::Refuse && wake == DesktopControlStep::ObserveAgain && op == DesktopControlStep::ConfirmAndReturn(7u64));
}

#[test]
fn confirm_deadline_step_contract() {
    let expired = confirm_deadline_step(Some(0), ConfirmMode::Renewal);
    let fresh = confirm_deadline_step(Some(1), ConfirmMode::Fresh);
    let renewal = confirm_deadline_step(Some(1), ConfirmMode::Renewal);
    assert!(expired == ConfirmDeadlineStep::Refuse && fresh == ConfirmDeadlineStep::Continue && renewal == ConfirmDeadlineStep::CheckPriorLease);
}

#[test]
fn confirm_drain_prior_contract() {
    let fresh = confirm_drain_prior(ConfirmMode::Fresh);
    let renewal = confirm_drain_prior(ConfirmMode::Renewal);
    assert!(fresh && !renewal);
}

#[test]
fn confirm_reservation_contract() {
    let fresh = confirm_reservation(ConfirmMode::Fresh, true);
    let renewal = confirm_reservation(ConfirmMode::Renewal, true);
    let available = confirm_reservation(ConfirmMode::Renewal, false);
    assert!(!fresh && renewal && !available);
}

#[test]
fn desktop_registration_contract() {
    let admitted = desktop_registration(Some(7u64), 9, false);
    let busy = desktop_registration(Some(7u64), 9, true);
    let absent = desktop_registration::<u64>(None, 9, false);
    assert!(admitted == DesktopRegistration::Reserve { owner: 7u64, revision: 9 } && busy == DesktopRegistration::Refuse && absent == DesktopRegistration::Refuse);
}

#[test]
fn desktop_owned_completion_contract() {
    let complete = desktop_owned_completion(Some(7u64), 9, 9);
    let replaced = desktop_owned_completion(Some(7u64), 9, 10);
    let legacy = desktop_owned_completion::<u64>(None, 9, 9);
    assert!(complete && !replaced && !legacy);
}

#[test]
fn desktop_floor_file_contract() {
    let regular = desktop_floor_file(7u64, true);
    let directory = desktop_floor_file(7u64, false);
    assert!(regular == Some(7u64) && directory.is_none());
}

#[test]
fn desktop_pending_floor_contract() {
    let opened = desktop_pending_floor(Ok(17u64), 9u64, 2);
    let occupied = desktop_pending_floor::<u64, u64>(Err(2), 9, 2);
    let failed = desktop_pending_floor::<u64, u64>(Err(3), 9, 2);
    assert!(opened == DesktopPendingFloor::Use(9u64, 17u64) && occupied == DesktopPendingFloor::Retry && failed == DesktopPendingFloor::Refuse);
}
