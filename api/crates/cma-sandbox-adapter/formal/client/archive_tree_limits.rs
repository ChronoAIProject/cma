use cma_sandbox_adapter::archive_source::tree_limits::archive_walk_budget_allowed;
use cma_sandbox_adapter::archive_source::tree_limits::{
    archive_depth_allowed, archive_entry_slot_available,
};
use vstd::prelude::*;

verus! {

pub fn check_archive_depth(depth: usize) {
    let allowed = archive_depth_allowed(depth);
    assert(!allowed == (depth > 64)); // checks archive_depth_rule with check_archive_depth in archive_tree_bounds_include_the_last_entry
    let root = archive_depth_allowed(0);
    let last = archive_depth_allowed(64);
    let too_deep = archive_depth_allowed(65);
    assert(root && last && !too_deep);
}

pub fn check_archive_entry_slot(count: usize) {
    let available = archive_entry_slot_available(count);
    assert(!available == (count >= 200_000)); // checks archive_entry_slot_rule with check_archive_entry_slot in archive_tree_bounds_include_the_last_entry
    let last = archive_entry_slot_available(199_999);
    let full = archive_entry_slot_available(200_000);
    let maximum = archive_entry_slot_available(usize::MAX);
    assert(last && !full && !maximum);
}

pub fn check_archive_walk_budget(depth: usize, count: usize) {
    let allowed = archive_walk_budget_allowed(depth, count);
    assert(allowed == (depth <= 64 && count <= 199_999)); // checks archive_walk_budget_rule with archive_tree_limits::check_archive_walk_budget in archive_core::archive_tree_bounds_include_the_last_entry
}

}
