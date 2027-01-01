use cma_core_store::agent_log_storage::inactivity::rules::{
    metadata_schema_matches, page_rows, page_sizes, point_size, read_progress, size_projection, tip, tip_matches, version, ProgressRead,
};
use vstd::prelude::*;

verus! {

pub fn only_the_observed_head_confirms_the_tip(sequence: u64, head: u64) {
    let observed = tip_matches(Some(sequence), head);
    let exact = tip_matches(Some(7), 7);
    let stale = tip_matches(Some(6), 7);
    let ahead = tip_matches(Some(8), 7);
    let absent = tip_matches(None, 7);
    let ghost expected = observed == (sequence == head) && exact && !stale && !ahead && !absent;
    assert(expected); // checks dormant_tip_matches with inactivity_read_plan_client::only_the_observed_head_confirms_the_tip in agent_log_strand_c::dormant_metadata_keeps_original_bson_widths
}

pub fn quarantine_precedes_optional_progress() {
    let refused = read_progress(true, Some(29u64));
    let missing = read_progress(false, None::<u64>);
    let decoded = read_progress(false, Some(19u64));
    let ghost exact = refused is Quarantined && missing is Missing
        && (decoded matches ProgressRead::Decode(value) && value == 19);
    assert(exact); // checks dormant_progress_read with inactivity_read_plan_client::quarantine_precedes_optional_progress in agent_log_strand_c::dormant_progress_preserves_bson_fields_and_refusals
}

pub fn projection_selects_integer_version_or_null() {
    let plan = version();
    let ghost exact = plan.condition@ == "$cond"@ && plan.in_types@ == "$in"@
        && plan.type_of@ == "$type"@ && plan.source@ == "$document_schema_version"@
        && plan.integer_types@[0]@ == "int"@ && plan.integer_types@[1]@ == "long"@ && plan.fallback is Null;
    assert(exact); // checks dormant_version_projection with inactivity_read_plan_client::projection_selects_integer_version_or_null in agent_log_strand_c::dormant_read_plans_keep_metadata_and_exact_boundaries
}

pub fn tip_selects_the_latest_sequence(id: &str) {
    let plan = tip(id);
    let ghost exact = plan.identity.0@ == "agent_id"@ && plan.identity.1@ == id@
        && plan.sort.0@ == "seq"@ && plan.sort.1 == -1 && plan.hint@ == "agent_log_sequence"@
        && plan.metadata.omit_id.0@ == "_id"@ && plan.metadata.omit_id.1 == 0
        && plan.metadata.sequence.0@ == "seq"@ && plan.metadata.sequence.1 == 1
        && plan.metadata.schema@ == "document_schema_version"@;
    assert(exact); // checks dormant_tip_query with inactivity_read_plan_client::tip_selects_the_latest_sequence in agent_log_strand_c::dormant_read_plans_keep_metadata_and_exact_boundaries
}

pub fn size_is_the_signed_root_bson_size() {
    let plan = size_projection();
    let ghost exact = plan.field@ == "bytes"@ && plan.long@ == "$toLong"@
        && plan.bson_size@ == "$bsonSize"@ && plan.root@ == "$$ROOT"@;
    assert(exact); // checks dormant_size_projection with inactivity_read_plan_client::size_is_the_signed_root_bson_size in agent_log_strand_c::dormant_read_plans_keep_metadata_and_exact_boundaries
}

pub fn measurements_start_after_the_observed_head(id: &str) {
    let plan = page_sizes(id, Some(7));
    let empty = page_sizes(id, None);
    let ghost exact = plan.filter.identity.0@ == "agent_id"@ && plan.filter.identity.1@ == id@
        && (plan.filter.sequence matches Some((field, comparison, sequence))
            && field@ == "seq"@ && comparison@ == "$gt"@ && sequence == 7)
        && empty.filter.sequence.is_none()
        && plan.stages@[0]@ == "$match"@ && plan.stages@[1]@ == "$sort"@
        && plan.stages@[2]@ == "$limit"@ && plan.stages@[3]@ == "$project"@
        && plan.sort.0@ == "seq"@ && plan.sort.1 == 1 && plan.limit == 128
        && plan.hint@ == "agent_log_sequence"@;
    assert(exact); // checks dormant_page_sizes with inactivity_read_plan_client::measurements_start_after_the_observed_head in agent_log_strand_c::dormant_read_plans_keep_metadata_and_exact_boundaries
}

pub fn one_measurement_matches_row_and_agent(row: &str, id: &str) {
    let plan = point_size(row, id);
    let ghost exact = plan.identity.0@ == "_id"@ && plan.identity.1@ == row@
        && plan.agent.0@ == "agent_id"@ && plan.agent.1@ == id@
        && plan.stages@[0]@ == "$match"@ && plan.stages@[1]@ == "$project"@
        && plan.omit_id.0@ == "_id"@ && plan.omit_id.1 == 0 && plan.schema@ == "document_schema_version"@;
    assert(exact); // checks dormant_point_size with inactivity_read_plan_client::one_measurement_matches_row_and_agent in agent_log_strand_c::dormant_read_plans_keep_metadata_and_exact_boundaries
}

pub fn page_rows_preserve_the_closed_observed_interval(id: &str) {
    let plan = page_rows(id, 9, 9);
    let ghost exact = plan.filter.identity.0@ == "agent_id"@ && plan.filter.identity.1@ == id@
        && plan.filter.sequence@ == "seq"@ && plan.filter.lower.0@ == "$gte"@ && plan.filter.lower.1 == 9
        && plan.filter.upper.0@ == "$lte"@ && plan.filter.upper.1 == 9
        && plan.sort == 1 && plan.hint@ == "agent_log_sequence"@;
    assert(exact); // checks dormant_page_rows with inactivity_read_plan_client::page_rows_preserve_the_closed_observed_interval in agent_log_strand_c::dormant_read_plans_keep_metadata_and_exact_boundaries
}

pub fn only_the_current_version_confirms_dormant_metadata(version: i64) {
    let observed = metadata_schema_matches(Some(version));
    let current = metadata_schema_matches(Some(1));
    let newer = metadata_schema_matches(Some(2));
    let absent = metadata_schema_matches(None);
    let ghost expected = observed == (version == 1) && current && !newer && !absent;
    assert(expected); // checks dormant_metadata_schema with inactivity_read_plan_client::only_the_current_version_confirms_dormant_metadata in agent_log_strand_c::dormant_metadata_keeps_original_bson_widths
}

}
