use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::ledger_aborted::{
    abandoned_stamp, conversion_stage_entry, reserve_prefix_fits, unpublished_file, unpublished_inventory_matches,
    unpublished_barrier, unpublished_database, unpublished_removal_order, unpublished_stage,
    Stamp, UnpublishedBarrier, UnpublishedDatabase,
};
use vstd::prelude::*;

verus! {

pub fn check_abandoned_stamp() {
    let directory = abandoned_stamp(true, false, 4, 5, 5, 6, 7, 0o700, 10);
    let foreign = abandoned_stamp(true, false, 4, 4, 5, 6, 7, 0o700, 10);
    let accepted = match directory {
        Some(stamp) => stamp.device == 6 && stamp.inode == 7 && stamp.mode == 0o700 && stamp.size == 0 && stamp.directory,
        None => false,
    };
    assert(accepted && foreign.is_none()); // checks abandoned_stamp_rule with ledger_aborted_client::check_abandoned_stamp in ledger_aborted::owned_artifact_stamp_preserves_exact_identity
}

pub fn check_unpublished_file() {
    assert(0o600u32 & 0o077 == 0) by (bit_vector);
    let fits = unpublished_file(true, 1, 1, 1, 0o600, 16, 16);
    let too_large = unpublished_file(true, 1, 1, 1, 0o600, 17, 16);
    assert(fits && !too_large); // checks unpublished_file_rule with ledger_aborted_client::check_unpublished_file in ledger_aborted::unpublished_file_respects_its_supplied_bound
}

pub fn check_unpublished_stage() {
    assert(0o700u32 & 0o077 == 0) by (bit_vector);
    assert(0o750u32 & 0o077 != 0) by (bit_vector);
    let allowed = unpublished_stage(true, 0o700);
    let group_visible = unpublished_stage(true, 0o750);
    let nondirectory = unpublished_stage(false, 0o700);
    assert(allowed && !group_visible && !nondirectory); // checks unpublished_stage_rule with ledger_aborted_client::check_unpublished_stage in ledger_aborted::incomplete_stage_must_be_a_private_directory
}

pub fn check_reserve_prefix() {
    let accepted = reserve_prefix_fits(16, 16, &[]);
    let oversize = reserve_prefix_fits(17, 16, &[]);
    assert(accepted == Some(16u64) && oversize.is_none()); // checks reserve_prefix_rule with ledger_aborted_client::check_reserve_prefix in ledger_aborted::reserve_prefix_requires_every_fill_byte_and_the_original_limit
}

pub fn check_conversion_stage_entry() {
    assert(0o700u32 & 0o077 == 0) by (bit_vector);
    let directory = Stamp { device: 1, inode: 2, mode: 0o700, size: 0, directory: true };
    let file = Stamp { device: 1, inode: 3, mode: 0o700, size: 0, directory: false };
    let root: &[PathPart] = &[];
    let allowed = conversion_stage_entry(&directory, root, root);
    let wrong_kind = conversion_stage_entry(&file, root, root);
    assert(allowed && !wrong_kind); // checks conversion_stage_entry_rule with ledger_aborted_client::check_conversion_stage_entry in ledger_aborted::only_the_conversion_root_may_be_a_directory
}

pub fn check_unpublished_inventory() {
    let original = Stamp { device: 1, inode: 2, mode: 0o600, size: 5, directory: false };
    let foreign = Stamp { device: 1, inode: 3, mode: 0o600, size: 5, directory: false };
    let initial = [(Vec::new(), &original)];
    let replacement = [(Vec::new(), &foreign)];
    let equal = unpublished_inventory_matches(&initial, &initial);
    let changed = unpublished_inventory_matches(&replacement, &initial);
    assert(equal && !changed); // checks unpublished_inventory_rule with ledger_aborted_client::check_unpublished_inventory in ledger_aborted::only_the_original_inventory_authorizes_removal
}

pub fn check_unpublished_database() {
    let stamp = Stamp { device: 1, inode: 2, mode: 0o600, size: 5, directory: false };
    let closed = unpublished_database(Some(&stamp), 7u8);
    let incomplete = unpublished_database(None, 7u8);
    assert(closed == UnpublishedDatabase::InspectClosed(7u8) && incomplete is InspectIncomplete); // checks unpublished_database_rule with ledger_aborted_client::check_unpublished_database in ledger_aborted::nonempty_database_requires_closed_inspection
}

pub fn check_unpublished_barrier() {
    let matching = unpublished_barrier(true, 3u8, Some(4u8));
    let missing_descriptor = unpublished_barrier(true, 3u8, None::<u8>);
    let absent = unpublished_barrier(false, 3u8, None::<u8>);
    assert(matching == UnpublishedBarrier::Verify(3u8, 4u8) && missing_descriptor is Hold && absent is Absent); // checks unpublished_barrier_rule with ledger_aborted_client::check_unpublished_barrier in ledger_aborted::an_existing_barrier_requires_the_closed_database_descriptor
}

pub fn check_unpublished_removal_order() {
    let paths = unpublished_removal_order([1u8, 2, 3, 4, 5], 6, 7, 8);
    assert(paths@[0] == 1 && paths@[4] == 5 && paths@[5] == 6 && paths@[6] == 7 && paths@[7] == 8); // checks unpublished_removal_order_rule with ledger_aborted_client::check_unpublished_removal_order in ledger_aborted::unpublished_markers_precede_database_reserve_and_writer
}

}
