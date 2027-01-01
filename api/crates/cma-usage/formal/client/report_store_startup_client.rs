use cma_usage::report_store_startup_rules::*;
use vstd::prelude::*;

verus! {

pub fn the_reporting_pool_uses_the_requested_max_size_and_fixed_other_limits() {
    let one = reporting_pool_settings(1);
    let pooled = reporting_pool_settings(16);
    assert(one.max_pool_size == 1 && pooled.max_pool_size == 16 && one.min_pool_size == 0 // checks reporting_pool_settings_rule as reporting_pool_settings with report_store_startup_client::the_reporting_pool_uses_the_requested_max_size_and_fixed_other_limits in report_store_startup_boundary::pool_configuration_overrides_the_parsed_driver_settings
        && pooled.max_connecting == 1 && pooled.connect_timeout_seconds == 2
        && pooled.server_selection_timeout_seconds == 2);
}

pub fn the_last_allowed_bulk_update_contains_two_hundred_entries() {
    let exact = report_bulk_update_allowed(200);
    let over = report_bulk_update_allowed(201);
    assert(exact && !over); // checks report_bulk_update_allowed_rule as report_bulk_update_allowed with report_store_startup_client::the_last_allowed_bulk_update_contains_two_hundred_entries in report_store_startup_boundary::bulk_update_bound_and_reply_failures_use_the_original_edges
}

pub fn a_bulk_reply_refuses_either_kind_of_driver_failure() {
    let empty = report_bulk_update_applied(Some(0), false);
    let absent = report_bulk_update_applied(None, false);
    let failed_write = report_bulk_update_applied(Some(1), false);
    let failed_concern = report_bulk_update_applied(None, true);
    assert(empty && absent && !failed_write && !failed_concern); // checks report_bulk_update_applied_rule as report_bulk_update_applied with report_store_startup_client::a_bulk_reply_refuses_either_kind_of_driver_failure in report_store_startup_boundary::bulk_update_bound_and_reply_failures_use_the_original_edges
}

}
