use cma_runtime::checkpoint_selection::*;
use cma_runtime::filesystem_rules::PathPart;
use vstd::prelude::*;

verus! {

pub fn check_checkpoint_root(directory: bool, symlink: bool) {
    let allowed = checkpoint_root_allowed(directory, symlink);
    assert(allowed ==> !symlink); // checks checkpoint_root_rule with checkpoint_selection_client::check_checkpoint_root in checkpoint_selection::checkpoint_collection_refuses_a_symlink_root
    let root = checkpoint_root_allowed(true, false);
    let alias = checkpoint_root_allowed(true, true);
    let file = checkpoint_root_allowed(false, false);
    assert(root && !alias && !file);
}

pub fn check_checkpoint_entry_selection(
    relative: &[PathPart<'_>], exclusions: &[Vec<PathPart<'_>>], entries: usize,
) {
    let choice = select_checkpoint_entry(relative, exclusions, entries);
    assert(choice is TooMany ==> entries >= 500_000); // checks checkpoint_entry_selection_rule with checkpoint_selection_client::check_checkpoint_entry_selection in checkpoint_selection::checkpoint_exclusions_precede_the_inclusive_entry_limit
    let inspect = select_checkpoint_entry(&[], &[], 499_999);
    let full = select_checkpoint_entry(&[], &[], 500_000);
    assert(inspect is Inspect && full is TooMany);
}

pub fn check_checkpoint_kind(directory: bool, file: bool, link: bool) {
    let kind = checkpoint_observed_kind(directory, file, link);
    assert(!directory && file ==> kind is File); // checks checkpoint_observed_kind_rule with checkpoint_selection_client::check_checkpoint_kind in checkpoint_selection::checkpoint_entry_kind_preserves_native_observation_order
    let dir = checkpoint_observed_kind(true, true, true);
    let file = checkpoint_observed_kind(false, true, true);
    let unsupported = checkpoint_observed_kind(false, false, false);
    assert(dir is Directory && file is File && unsupported is Unsupported);
}

pub fn check_checkpoint_target(root: &[PathPart<'_>], target: Option<&[PathPart<'_>]>) {
    let allowed = checkpoint_target_allowed(root, target);
    assert(allowed ==> target is Some); // checks checkpoint_target_rule with checkpoint_selection_client::check_checkpoint_target in checkpoint_selection::checkpoint_symlink_requires_a_normalized_target_within_root
    let absent = checkpoint_target_allowed(&[], None);
    let root = checkpoint_target_allowed(&[], Some(&[]));
    assert(!absent && root);
}

}
