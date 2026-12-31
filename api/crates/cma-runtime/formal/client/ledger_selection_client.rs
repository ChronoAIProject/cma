use cma_runtime::enforcement::same_bytes;
use cma_runtime::ledger_selection::{
    guard_inode_set_matches, guard_opening, guard_path_metadata, guard_writer_matches, ledger_open,
    retained_device_differs, retained_version_requires_conversion, selection_probe_name,
    selection_route, unpublished_step, LedgerOpen, SelectionProbe, SelectionRoute, UnpublishedObservation,
};
use vstd::prelude::*;

verus! {

pub fn check_guard_writer() {
    let matching = guard_writer_matches([(1u64, 2u64), (3, 4), (5, 6)], (5u64, 6u64));
    let first_slot = guard_writer_matches([(1u64, 2u64), (3, 4), (5, 6)], (1u64, 2u64));
    assert(matching && !first_slot); // checks guard_writer_rule with ledger_selection_client::check_guard_writer in ledger_selection::held_writer_must_match_the_lock_slot
}

pub fn check_guard_inode_set() {
    let coordinates = [(1u64, 2u64), (3, 4), (5, 6)];
    let matching = guard_inode_set_matches(coordinates, coordinates);
    let last = guard_inode_set_matches(coordinates, [(1u64, 2u64), (3, 4), (5, 7)]);
    assert(matching && !last); // checks guard_inode_set_rule with ledger_selection_client::check_guard_inode_set in ledger_selection::all_three_guarded_inodes_must_match
}

pub fn check_guard_opening() {
    let expected = [1u8, 2];
    let other = [1u8];
    let expected = expected.as_slice();
    let other = other.as_slice();
    assert(same_bytes(expected@, expected@));
    assert(other@.len() == 1 && expected@.len() == 2);
    assert(!same_bytes(other@, expected@));
    let new = guard_opening(Some(expected), expected, 3, 3, 4);
    let same = guard_opening(Some(expected), expected, 4, 3, 4);
    let past = guard_opening(Some(expected), expected, 2, 3, 4);
    let foreign = guard_opening(Some(other), expected, 3, 3, 4);
    assert(new is PublishSuccessor && same is VerifyExisting && past is Hold && foreign is Hold); // checks guard_opening_rule with ledger_selection_client::check_guard_opening in ledger_selection::only_the_admitted_store_can_open_its_generation
}

pub fn check_guard_path_metadata() {
    let directory = guard_path_metadata(0, true, false, 5);
    let lock = guard_path_metadata(2, false, true, 1);
    let no_links = guard_path_metadata(2, false, true, 0);
    assert(directory && lock && !no_links); // checks guard_path_metadata_rule with ledger_selection_client::check_guard_path_metadata in ledger_selection::guarded_path_slots_keep_their_original_file_requirements
}

pub fn check_selection_route() {
    let conversion = selection_route(SelectionProbe::Conversion, true);
    let missing = selection_route(SelectionProbe::Conversion, false);
    let fresh = selection_route(SelectionProbe::Fresh, true);
    let retained = selection_route(SelectionProbe::Manifest, true);
    let aborted = selection_route(SelectionProbe::Lock, true);
    assert(conversion is ResumeConversion && missing == SelectionRoute::Inspect(SelectionProbe::Fresh) && fresh is ResumeFresh && retained is OpenRetained && aborted is RecoverAborted); // checks selection_route_rule with ledger_selection_client::check_selection_route in ledger_selection::selection_uses_the_first_present_retained_artifact
}

pub fn check_ledger_open() {
    let held = ledger_open(Some(2u8), Some(3u8), Some(4u8), true);
    let absent = ledger_open(Some(2u8), None::<u8>, Some(4u8), true);
    let fresh = ledger_open(None::<u8>, Some(3u8), None::<u8>, true);
    let legacy = ledger_open(None::<u8>, Some(3u8), None::<u8>, false);
    assert(held == LedgerOpen::Retained(2u8, 3u8, Some(4u8)) && absent is Hold && fresh == LedgerOpen::Fresh(Some(3u8)) && legacy is Legacy); // checks ledger_open_rule with ledger_selection_client::check_ledger_open in ledger_selection::retained_selection_must_keep_its_original_writer
}

pub fn check_selection_probe_name() {
    let name = selection_probe_name(SelectionProbe::Fresh);
    let expected = ".mutation-ledger-v2.fresh.json";
    proof! { reveal_strlit(".mutation-ledger-v2.fresh.json"); }
    assert(name@ =~= expected@); // checks selection_probe_name_rule with ledger_selection_client::check_selection_probe_name in ledger_selection::selection_probe_keeps_its_exact_filename
}

pub fn check_unpublished_step() {
    let unassigned = unpublished_step(UnpublishedObservation::HomeAssigned(false));
    let binding = unpublished_step(UnpublishedObservation::HomeAssigned(true));
    let already_bound = unpublished_step(UnpublishedObservation::BindingPresent(true));
    let transfer = unpublished_step(UnpublishedObservation::BindingPresent(false));
    let state = unpublished_step(UnpublishedObservation::TransferEmpty(true));
    let nonempty = unpublished_step(UnpublishedObservation::TransferEmpty(false));
    assert(unassigned is Legacy && binding is InspectBinding && already_bound is Legacy && transfer is InspectTransfer && state is InspectState && nonempty is Legacy); // checks unpublished_step_rule with ledger_selection_client::check_unpublished_step in ledger_selection::unpublished_selection_preserves_the_freshness_observation_order
}

pub fn check_retained_version() {
    let historical = retained_version_requires_conversion(2);
    let current = retained_version_requires_conversion(4);
    assert(historical && !current); // checks retained_version_rule with ledger_selection_client::check_retained_version in ledger_selection::only_the_current_version_skips_conversion
}

pub fn check_retained_devices() {
    let first = retained_device_differs(None, 3);
    let unchanged = retained_device_differs(Some(3), 3);
    let different = retained_device_differs(Some(2), 3);
    assert(!first && !unchanged && different); // checks retained_device_difference_rule with ledger_selection_client::check_retained_devices in ledger_selection::device_diagnostic_requires_two_different_observations
}

}
