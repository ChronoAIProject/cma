use cma_usage::report_schema_rules::*;
use vstd::prelude::*;

verus! {

pub fn reporting_catalog_creates_expiry_and_queries_before_rollups() {
    let phases = report_schema_order();
    assert(phases@[0] is CollectionExpiry && phases@[1] is JobsAndRows // checks report_schema_order_rule as report_schema_order with report_schema_client::reporting_catalog_creates_expiry_and_queries_before_rollups in report_schema_boundary::reporting_schema_preserves_registration_order_and_stops_on_error
        && phases@[2] is SortedRows && phases@[3] is Charts && phases@[4] is Bindings
        && phases@[5] is MetricRollups && phases@[6] is AllocationRollups);
}

pub fn reporting_unique_indexes_do_not_imply_expiration() {
    let expires = report_index_options(false, true);
    let unique = report_index_options(true, false);
    assert(!expires.unique && expires.expiry_seconds == Some(0) // checks report_index_options_rule as report_index_options with report_schema_client::reporting_unique_indexes_do_not_imply_expiration in report_schema_boundary::report_indexes_keep_bson_key_order_and_opt_in_ttl
        && unique.unique && unique.expiry_seconds.is_none());
}

pub fn report_sort_has_both_directions_and_a_fixed_presence_order() {
    let owner = report_sort_pair("owner");
    assert(owner.sort@ == "owner"@ && owner.directions@[0] == 1 && owner.directions@[1] == -1 // checks report_sort_pair_rule as report_sort_pair with report_schema_client::report_sort_has_both_directions_and_a_fixed_presence_order in report_schema_boundary::report_page_indexes_keep_nulls_and_sandbox_tie_directions
        && owner.presence_direction == 1);
}

pub fn report_control_seeds_exact_id_and_only_one_absent_record() {
    let seed = report_control_seed("observer");
    assert(seed.key@ == "observer"@ && seed.version == 1 && seed.revision == 0 // checks report_control_seed_rule as report_control_seed with report_schema_client::report_control_seeds_exact_id_and_only_one_absent_record in report_schema_boundary::report_controls_seed_only_absent_rows_in_canonical_order
        && seed.lease_until == 0 && seed.holder@ == ""@ && seed.upsert && !seed.multi);
}

}
