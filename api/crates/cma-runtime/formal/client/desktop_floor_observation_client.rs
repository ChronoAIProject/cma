use cma_runtime::desktop_floor_observation::*;

use vstd::prelude::*;

verus! {

pub fn check_load() {
    let directory = floor_load_step(FloorMetadata::Found { directory: true, symlink: false }, 2);
    let linked = floor_load_step(FloorMetadata::Found { directory: true, symlink: true }, 2);
    let missing = floor_load_step(FloorMetadata::Error(2), 2);
    let denied = floor_load_step(FloorMetadata::Error(3), 2);
    assert(directory == FloorLoadStep::ReadMarker && linked == FloorLoadStep::Refuse && missing == FloorLoadStep::CheckLegacyMarker && denied == FloorLoadStep::Refuse); // checks floor_load_step_rule as floor-load with desktop_floor_observation_client::check_load in desktop_floor_observation::floor_load_step_contract
}

pub fn check_legacy() {
    let missing = absent_floor_legacy(FloorMetadata::Error(2), 2);
    let denied = absent_floor_legacy(FloorMetadata::Error(3), 2);
    let file = absent_floor_legacy(FloorMetadata::Found { directory: false, symlink: false }, 2);
    assert(missing && !denied && !file); // checks absent_floor_legacy_rule as floor-legacy with desktop_floor_observation_client::check_legacy in desktop_floor_observation::absent_floor_legacy_contract
}

pub fn check_marker() {
    let found = floor_marker_step(FloorMetadata::Found { directory: false, symlink: false }, 2);
    let missing = floor_marker_step(FloorMetadata::Error(2), 2);
    let denied = floor_marker_step(FloorMetadata::Error(3), 2);
    assert(found == FloorMarkerStep::Read && missing == FloorMarkerStep::WriteAndSyncParent && denied == FloorMarkerStep::Refuse); // checks floor_marker_step_rule as floor-marker with desktop_floor_observation_client::check_marker in desktop_floor_observation::floor_marker_step_contract
}

pub fn check_publish() {
    let saved = floor_publish_outcome::<u64, u64>(Ok(()), 3);
    let failed = floor_publish_outcome(Err(7u64), 3u64);
    assert(saved == FloorPublication::Keep && failed == FloorPublication::RemovePending(3u64, 7u64)); // checks floor_publish_outcome_rule as floor-publish with desktop_floor_observation_client::check_publish in desktop_floor_observation::floor_publish_outcome_contract
}

pub fn check_commit() {
    let committed = floor_state_after_write::<u64, u64>(Ok(()), 9);
    let failed = floor_state_after_write(Err(2u64), 9u64);
    assert(committed == FloorStateAfterWrite::Commit { record: 9u64, legacy_closed: true } && failed == FloorStateAfterWrite::Poison); // checks floor_state_after_write_rule as floor-commit with desktop_floor_observation_client::check_commit in desktop_floor_observation::floor_state_after_write_contract
}

pub fn check_poison() {
    let plan = poison_floor_state::<u64>();
    assert(plan.poisoned && plan.legacy_closed && plan.deadline.is_none()); // checks poison_floor_state_rule as floor-poison with desktop_floor_observation_client::check_poison in desktop_floor_observation::poison_floor_state_contract
}

pub fn check_owner() {
    let offered = desktop_registration_owner(Some(7u64));
    let absent = desktop_registration_owner::<u64>(None);
    assert(offered == Ok(7u64) && absent.is_err()); // checks desktop_registration_owner_rule as floor-owner with desktop_floor_observation_client::check_owner in desktop_floor_observation::desktop_registration_owner_contract
}

pub fn check_event() {
    let expired = desktop_control_event::<u64>(DesktopControlEvent::Deadline);
    let wake = desktop_control_event::<u64>(DesktopControlEvent::StateChanged);
    let op = desktop_control_event(DesktopControlEvent::Operation(7u64));
    assert(expired == DesktopControlStep::Refuse && wake == DesktopControlStep::ObserveAgain && op == DesktopControlStep::ConfirmAndReturn(7u64)); // checks desktop_control_event_rule as floor-event with desktop_floor_observation_client::check_event in desktop_floor_observation::desktop_control_event_contract
}

pub fn check_deadline() {
    let expired = confirm_deadline_step(Some(0), ConfirmMode::Renewal);
    let fresh = confirm_deadline_step(Some(1), ConfirmMode::Fresh);
    let renewal = confirm_deadline_step(Some(1), ConfirmMode::Renewal);
    assert(expired == ConfirmDeadlineStep::Refuse && fresh == ConfirmDeadlineStep::Continue && renewal == ConfirmDeadlineStep::CheckPriorLease); // checks confirm_deadline_step_rule as floor-deadline with desktop_floor_observation_client::check_deadline in desktop_floor_observation::confirm_deadline_step_contract
}

pub fn check_drain() {
    let fresh = confirm_drain_prior(ConfirmMode::Fresh);
    let renewal = confirm_drain_prior(ConfirmMode::Renewal);
    assert(fresh && !renewal); // checks confirm_drain_prior_rule as floor-drain with desktop_floor_observation_client::check_drain in desktop_floor_observation::confirm_drain_prior_contract
}

pub fn check_reservation() {
    let fresh = confirm_reservation(ConfirmMode::Fresh, true);
    let renewal = confirm_reservation(ConfirmMode::Renewal, true);
    let available = confirm_reservation(ConfirmMode::Renewal, false);
    assert(!fresh && renewal && !available); // checks confirm_reservation_rule as floor-reservation with desktop_floor_observation_client::check_reservation in desktop_floor_observation::confirm_reservation_contract
}

pub fn check_registration() {
    let admitted = desktop_registration(Some(7u64), 9, false);
    let busy = desktop_registration(Some(7u64), 9, true);
    let absent = desktop_registration::<u64>(None, 9, false);
    assert(admitted == DesktopRegistration::Reserve { owner: 7u64, revision: 9 } && busy == DesktopRegistration::Refuse && absent == DesktopRegistration::Refuse); // checks desktop_registration_rule as floor-registration with desktop_floor_observation_client::check_registration in desktop_floor_observation::desktop_registration_contract
}

pub fn check_completion() {
    let complete = desktop_owned_completion(Some(7u64), 9, 9);
    let replaced = desktop_owned_completion(Some(7u64), 9, 10);
    let legacy = desktop_owned_completion::<u64>(None, 9, 9);
    assert(complete && !replaced && !legacy); // checks desktop_owned_completion_rule as floor-completion with desktop_floor_observation_client::check_completion in desktop_floor_observation::desktop_owned_completion_contract
}

pub fn check_file() {
    let regular = desktop_floor_file(7u64, true);
    let directory = desktop_floor_file(7u64, false);
    assert(regular == Some(7u64) && directory.is_none()); // checks desktop_floor_file_rule as floor-file with desktop_floor_observation_client::check_file in desktop_floor_observation::desktop_floor_file_contract
}

pub fn check_pending() {
    let opened = desktop_pending_floor(Ok(17u64), 9u64, 2);
    let occupied = desktop_pending_floor::<u64, u64>(Err(2), 9, 2);
    let failed = desktop_pending_floor::<u64, u64>(Err(3), 9, 2);
    assert(opened == DesktopPendingFloor::Use(9u64, 17u64) && occupied == DesktopPendingFloor::Retry && failed == DesktopPendingFloor::Refuse); // checks desktop_pending_floor_rule as floor-pending with desktop_floor_observation_client::check_pending in desktop_floor_observation::desktop_pending_floor_contract
}

}
