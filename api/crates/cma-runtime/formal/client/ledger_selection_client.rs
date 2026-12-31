use cma_runtime::ledger_selection::{
    guard_inode_set_matches, guard_opening, guard_path_metadata, guard_writer_matches,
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
    let new = guard_opening(Some(&[1, 2]), &[1, 2], 3, 3, 4);
    let same = guard_opening(Some(&[1, 2]), &[1, 2], 4, 3, 4);
    let past = guard_opening(Some(&[1, 2]), &[1, 2], 2, 3, 4);
    let foreign = guard_opening(Some(&[1, 3]), &[1, 2], 3, 3, 4);
    assert(new is PublishSuccessor && same is VerifyExisting && past is Hold && foreign is Hold); // checks guard_opening_rule with ledger_selection_client::check_guard_opening in ledger_selection::only_the_admitted_store_can_open_its_generation
}

pub fn check_guard_path_metadata() {
    let directory = guard_path_metadata(0, true, false, 5);
    let lock = guard_path_metadata(2, false, true, 1);
    let no_links = guard_path_metadata(2, false, true, 0);
    assert(directory && lock && !no_links); // checks guard_path_metadata_rule with ledger_selection_client::check_guard_path_metadata in ledger_selection::guarded_path_slots_keep_their_original_file_requirements
}

}
