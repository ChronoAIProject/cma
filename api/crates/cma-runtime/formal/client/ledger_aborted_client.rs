use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::ledger_aborted::{
    abandoned_stamp, conversion_stage_entry, reserve_prefix_fits, unpublished_file, unpublished_inventory_matches,
    unpublished_stage, Stamp,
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

}
