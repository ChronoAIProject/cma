use cma_sandbox_contract::ingress_budget::sizing_rules::{
    allocation_size_suffix, allocation_total, array_capacity, attachment_limit, available_capacity, channel_capacity, channel_capacity_rule,
    class_pool_capacity, component_owner_capacity, data_capacity, initial_floors_fit, permit_count, process_storage_capacity, resident_bootstrap_capacity, same_class_bounds, scope_extension_storage, semaphore_storage_capacity,
    shared_owner_capacity, source_operation_storage, split_fits, with_process_floor,
};
use vstd::prelude::*;

verus! {

pub fn check_initial_floors_fit() {
    let available = initial_floors_fit(13, 3, 5, 4);
    assert(available); // checks initial_ingress_floors_rule with sizing_rules_client::check_initial_floors_fit in sizing_rules::initial_floors_fit_handles_exact_bounds
    let exact = initial_floors_fit(12, 3, 5, 4);
    assert(!exact);
    let no_control = initial_floors_fit(13, 0, 5, 4);
    assert(!no_control);
    let overflow = initial_floors_fit(13, usize::MAX, 5, 4);
    assert(!overflow);
}

pub fn check_with_process_floor() {
    let next = with_process_floor(21, 4, 3, 5, 8);
    assert(next == Some(13)); // checks ingress_process_floor_rule with sizing_rules_client::check_with_process_floor in sizing_rules::with_process_floor_handles_exact_bounds
    let exact = with_process_floor(20, 4, 3, 5, 8);
    assert(exact is None);
    let overflow = with_process_floor(21, 4, 3, usize::MAX, 1);
    assert(overflow is None);
}

pub fn check_allocation_total() {
    let allocations = [7usize, 3usize];
    let total = allocation_total(&allocations);
    reveal_with_fuel(allocation_size_suffix, 4);
    assert(total == Some(10)); // checks ingress_allocation_total_rule with sizing_rules_client::check_allocation_total in sizing_rules::allocation_total_keeps_exact_bytes_and_refusal_phase
    let overflow = [usize::MAX, 1usize];
    let refused = allocation_total(&overflow);
    assert(refused is None);
}


pub fn check_available_capacity() {
    let class = available_capacity(19, Some(7));
    assert(class == 7); // checks available_capacity_rule with sizing_rules_client::check_available_capacity in sizing_rules::capacity_respects_admitted_floors_and_both_permit_counts
    let root = available_capacity(7, Some(19));
    assert(root == 7);
    let unclassified = available_capacity(19, None);
    assert(unclassified == 19);
    let empty = available_capacity(19, Some(0));
    assert(empty == 0);
}

pub fn check_data_capacity() {
    let data = data_capacity(19, 3, 5, 7);
    assert(data == 4); // checks data_capacity_rule with sizing_rules_client::check_data_capacity in sizing_rules::capacity_respects_admitted_floors_and_both_permit_counts
    let empty = data_capacity(15, 3, 5, 7);
    assert(empty == 0);
}


pub fn check_permit_count() {
    let exact = permit_count(u32::MAX as usize);
    assert(exact == Some(u32::MAX)); // checks permit_count_rule with sizing_rules_client::check_permit_count in sizing_rules::permit_count_and_split_keep_the_exact_boundaries
    let small = permit_count(1);
    assert(small == Some(1));
}

pub fn check_split_fits() {
    let exact = split_fits(19, 19);
    assert(exact); // checks split_fits_rule with sizing_rules_client::check_split_fits in sizing_rules::permit_count_and_split_keep_the_exact_boundaries
    let excess = split_fits(19, 20);
    assert(!excess);
    let empty = split_fits(0, 0);
    assert(empty);
}


pub fn check_array_capacity() {
    let bytes = array_capacity(7, 3);
    assert(bytes == Some(21)); // checks array_capacity_rule with sizing_rules_client::check_array_capacity in sizing_rules::container_layout_uses_the_original_checked_counts
    let overflow = array_capacity(usize::MAX, 2);
    assert(overflow is None);
    let zero = array_capacity(usize::MAX, 0);
    assert(zero == Some(0));
}

pub fn check_same_class_bounds() {
    let counts = (19, 3, 5, 7);
    let different_limit = same_class_bounds(counts, counts, Some(1), Some(2));
    assert(!different_limit); // checks class_bounds_match_rule with sizing_rules_client::check_same_class_bounds in sizing_rules::installed_class_bounds_refuse_a_changed_floor_or_attachment_limit
    let missing_limit = same_class_bounds(counts, counts, None, Some(1));
    assert(!missing_limit);
    let different_metadata = same_class_bounds(counts, (19, 3, 5, 8), Some(1), Some(1));
    assert(!different_metadata);
    let same = same_class_bounds(counts, counts, Some(1), Some(1));
    assert(same);
}

pub fn check_semaphore_storage_capacity() {
    let unsupported = semaphore_storage_capacity(false, usize::MAX, 5, 7, 11);
    assert(unsupported matches Err(phase) && phase@ == "unsupported class pool layout"@); // checks semaphore_storage_capacity_rule with sizing_rules_client::check_semaphore_storage_capacity in sizing_rules::class_pool_storage_keeps_the_target_layout_and_refusal
    let fits = semaphore_storage_capacity(true, 3, 5, 7, 11);
    assert(fits == Ok(26));
    let overflow = semaphore_storage_capacity(true, usize::MAX, 5, 7, 11);
    assert(overflow matches Err(phase) && phase@ == "semaphore storage"@);
}

pub fn check_channel_capacity() {
    let bytes = channel_capacity(33, 3, 64, 2, 12, 4, 11);
    assert(usize::MAX as int >= 571);
    assert(channel_capacity_rule(33, 3, 64, 2, 12, 4, 11, Some(571))) by (compute);
    assert(channel_capacity_rule(33, 3, 64, 2, 12, 4, 11, bytes));
    assert(bytes == Some(571)); // checks channel_capacity_rule with sizing_rules_client::check_channel_capacity in sizing_rules::container_layout_uses_the_original_checked_counts
    let small_word = channel_capacity(17, 1, 32, 2, 12, 4, 11);
    assert(channel_capacity_rule(17, 1, 32, 2, 12, 4, 11, Some(251))) by (compute);
    assert(channel_capacity_rule(17, 1, 32, 2, 12, 4, 11, small_word));
    assert(small_word == Some(251));
    let overflow = channel_capacity(1, usize::MAX, 64, 0, 0, 0, 0);
    assert(overflow is None);
}


pub fn check_scope_extension_storage() {
    let unsupported = scope_extension_storage(false, "extra", usize::MAX, 5, 13);
    assert(unsupported matches Err(reason) && reason@ == "unsupported scope extension platform layout"@); // checks scope_extension_storage_rule with sizing_rules_client::check_scope_extension_storage in sizing_rules::scope_extension_preserves_layout_first_and_original_overflow_phase
    let fits = scope_extension_storage(true, "extra", 3, 5, 13);
    assert(fits == Ok(21));
    let overflow = scope_extension_storage(true, "extra", usize::MAX, 5, 13);
    assert(overflow matches Err(reason) && reason@ == "extra"@);
}


pub fn check_process_storage_capacity() {
    let retained = process_storage_capacity(23, 5, 7);
    assert(retained == 11); // checks process_storage_capacity_rule with sizing_rules_client::check_process_storage_capacity in sizing_rules::process_storage_reports_only_the_added_bytes
    let original = process_storage_capacity(12, 5, 7);
    assert(original == 0);
}


pub fn check_class_pool_capacity() {
    let charge = class_pool_capacity(53);
    assert(charge == Some(159)); // checks class_pool_capacity_rule with sizing_rules_client::check_class_pool_capacity in sizing_rules::class_pool_allowance_matches_three_semaphores
    let exact = (u32::MAX / 3) as usize;
    let admitted = class_pool_capacity(exact);
    assert(admitted == Some(u32::MAX as usize));
    let refused = class_pool_capacity(exact + 1);
    assert(refused is None);
}

pub fn check_component_owner_capacity() {
    let charge = component_owner_capacity(71, 53);
    assert(charge == Some(124)); // checks component_owner_capacity_rule with sizing_rules_client::check_component_owner_capacity in sizing_rules::component_allowance_preserves_both_arc_layouts
    let exact = component_owner_capacity(u32::MAX as usize - 1, 1);
    assert(exact == Some(u32::MAX as usize));
    let refused = component_owner_capacity(u32::MAX as usize, 1);
    assert(refused is None);
}


pub fn check_shared_owner_capacity() {
    let total = shared_owner_capacity(71, 53);
    assert(total == 124); // checks shared_owner_capacity_rule with sizing_rules_client::check_shared_owner_capacity in sizing_rules::shared_owner_charge_includes_both_arcs
    let limit = shared_owner_capacity(usize::MAX - 3, 3);
    assert(limit == usize::MAX);
}


pub fn check_source_operation_storage() {
    let bytes = source_operation_storage("source fixture", 11, 23, 47);
    assert(bytes == Ok(81)); // checks source_operation_storage_rule with sizing_rules_client::check_source_operation_storage in sizing_rules::source_future_charge_covers_work_box_and_scope
    let exact = source_operation_storage("maximum source", u32::MAX as usize - 2, 1, 1);
    assert(exact == Ok(u32::MAX as usize));
    let refused = source_operation_storage("overflow source", u32::MAX as usize - 2, 1, 2);
    assert(refused == Err("overflow source"));
}

pub fn check_attachment_limit() {
    let retained = attachment_limit(17);
    assert(retained == Some(17)); // checks attachment_limit_rule with sizing_rules_client::check_attachment_limit in sizing_rules::attachment_limit_refuses_zero_and_preserves_the_supplied_maximum
    let empty = attachment_limit(0);
    assert(empty is None);
    let max = attachment_limit(usize::MAX);
    assert(max == Some(usize::MAX));
}

pub fn check_resident_bootstrap_capacity() {
    let retained = resident_bootstrap_capacity(69, 41);
    assert(retained == 28); // checks resident_bootstrap_capacity_rule with sizing_rules_client::check_resident_bootstrap_capacity in sizing_rules::class_pool_allowance_matches_three_semaphores
    let no_bootstrap = resident_bootstrap_capacity(41, 41);
    assert(no_bootstrap == 0);
}

}
