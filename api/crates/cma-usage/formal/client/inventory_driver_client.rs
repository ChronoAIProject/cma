use cma_usage::inventory_driver_rules::*;
use vstd::prelude::*;

verus! {

pub fn budget_inventory_limits_keep_inclusive_bounds_and_require_a_page_size() {
    let maximum = InventoryLimits {
        page_size: 128, rows: 100_000, pages: 4_096, source_bytes: 67_108_864,
        output_bytes: 16_777_216, timeout_ns: 60_000_000_000,
    };
    let allowed = inventory_limits_admitted(&maximum);
    let zero_page = inventory_limits_admitted(&InventoryLimits { page_size: 0, ..maximum });
    assert(allowed && !zero_page); // checks inventory_limits_admitted_rule as inventory_limits_admitted with inventory_driver_client::budget_inventory_limits_keep_inclusive_bounds_and_require_a_page_size in inventory_driver_boundary::inventory_checks_exact_limits_scope_and_receipt_counts
}

pub fn inventory_cli_requires_the_literal_flag_and_exactly_one_path() {
    proof {
        reveal_strlit("--turn-budget-inventory");
        reveal_strlit("--turn-budget-inventory-copy");
        reveal_strlit("/tmp/inventory");
    }
    let accepted = inventory_destination_argument(&["--turn-budget-inventory", "/tmp/inventory"]);
    let extended = inventory_destination_argument(&["--turn-budget-inventory-copy", "/tmp/inventory"]);
    let more = inventory_destination_argument(&["--turn-budget-inventory", "/tmp/inventory", "other"]);
    assert((accepted matches Some(path) && path@ == "/tmp/inventory"@) && extended.is_none() && more.is_none()); // checks inventory_destination_argument_rule as inventory_destination_argument with inventory_driver_client::inventory_cli_requires_the_literal_flag_and_exactly_one_path in inventory_driver_boundary::filesystem::inventory_command_checks_arguments_and_destination_before_configuration
}

pub fn reopen_requires_one_private_regular_link_to_the_same_identity() {
    let before = InventoryPublishedFile {
        regular: true, mode: 0o100600, links: 1,
        identity: InventoryFileIdentity { device: 1, inode: 3 },
    };
    let original = inventory_reopened_file(&before, &InventoryFileIdentity { device: 1, inode: 3 });
    let changed = inventory_reopened_file(&before, &InventoryFileIdentity { device: 1, inode: 4 });
    let linked = inventory_reopened_file(
        &InventoryPublishedFile { links: 2, ..before },
        &InventoryFileIdentity { device: 1, inode: 3 },
    );
    assert(original && !changed && !linked); // checks inventory_reopened_file_rule as inventory_reopened_file with inventory_driver_client::reopen_requires_one_private_regular_link_to_the_same_identity in inventory_driver_boundary::filesystem::inventory_publisher_requires_exact_bytes_and_create_only_destination
}

pub fn scope_recheck_refuses_a_replaced_collection() {
    proof {
        reveal_strlit("cut");
        reveal_strlit("replacement");
    }
    let original = inventory_scope_matches("cut", "cut");
    let replaced = inventory_scope_matches("cut", "replacement");
    assert(original && !replaced); // checks inventory_scope_matches_rule as inventory_scope_matches with inventory_driver_client::scope_recheck_refuses_a_replaced_collection in inventory_driver_boundary::inventory_checks_exact_limits_scope_and_receipt_counts
}

pub fn receipt_reports_only_the_unsettled_part_of_the_selected_count() {
    let empty = inventory_unresolved_count(2, 2);
    let unresolved = inventory_unresolved_count(5, 2);
    let conflicting = inventory_unresolved_count(2, 5);
    assert(empty == Some(0) && unresolved == Some(3) && conflicting.is_none()); // checks inventory_unresolved_count_rule as inventory_unresolved_count with inventory_driver_client::receipt_reports_only_the_unsettled_part_of_the_selected_count in inventory_driver_boundary::inventory_checks_exact_limits_scope_and_receipt_counts
}

pub fn inventory_dispatch_accepts_the_original_ascii_prefix() {
    let flag: &[u8] = &[b'o', b'p'];
    let extended: &[u8] = &[b'o', b'p', b'x'];
    let foreign: &[u8] = &[b'o', b'q'];
    assert(inventory_has_command_prefix(extended@, flag@));
    assert(!inventory_has_command_prefix(foreign@, flag@));
    let exact = inventory_command_prefix(flag, flag);
    let longer = inventory_command_prefix(extended, flag);
    let wrong = inventory_command_prefix(foreign, flag);
    assert(exact && longer && !wrong); // checks inventory_command_prefix_rule as inventory_command_prefix with inventory_driver_client::inventory_dispatch_accepts_the_original_ascii_prefix in inventory_driver_boundary::filesystem::inventory_command_checks_arguments_and_destination_before_configuration
}

pub fn inventory_dispatch_considers_every_argument() {
    let flag: &[u8] = &[b'o', b'p'];
    let first: &[u8] = &[b'x'];
    let last: &[u8] = &[b'o', b'p', b'x'];
    assert(inventory_has_command_prefix(last@, flag@));
    assert(!inventory_has_command_prefix(first@, flag@));
    let later = inventory_command_selected(&[first, last], flag);
    let unrelated = inventory_command_selected(&[first], flag);
    let empty = inventory_command_selected(&[], flag);
    assert(later && !unrelated && !empty); // checks inventory_command_selected_rule as inventory_command_selected with inventory_driver_client::inventory_dispatch_considers_every_argument in inventory_driver_boundary::filesystem::inventory_command_checks_arguments_and_destination_before_configuration
}

pub fn inventory_target_check_requires_the_real_canonical_parent_and_absence() {
    let noncanonical = inventory_destination_plan(false, Some(true));
    let unchecked = inventory_destination_plan(true, None);
    let existing = inventory_destination_plan(true, Some(false));
    let missing = inventory_destination_plan(true, Some(true));
    assert((noncanonical is Refuse) && unchecked is CheckTarget && existing is Refuse && missing is Create); // checks inventory_destination_plan_rule as inventory_destination_plan with inventory_driver_client::inventory_target_check_requires_the_real_canonical_parent_and_absence in inventory_driver_boundary::filesystem::inventory_command_checks_arguments_and_destination_before_configuration
}

}
