use cma_usage::{report_projection_writer_rules::*, sandbox_metrics::MetricsError};
use vstd::prelude::*;

verus! {

pub fn projection_schema_inspects_only_when_enabled_and_refuses_every_recorded_finding() {
    let disabled = projection_schema_action(false, Some(4));
    let plan = projection_schema_action(true, None);
    let clean = projection_schema_action(true, Some(0));
    let mismatched = projection_schema_action(true, Some(1));
    assert(disabled is Ready && plan is Inspect && clean is Ready && mismatched is Unavailable); // checks projection_schema_action_rule as aggregate_writer_schema_action with aggregate_projection_writer_client::projection_schema_inspects_only_when_enabled_and_refuses_every_recorded_finding in report_projection_writer_boundary::projection_schema_inspects_only_when_enabled_and_refuses_every_recorded_finding
}

pub fn projection_budget_is_the_smaller_limit_less_stored_bytes() {
    let reserved = projection_writer_budget(100, 80, 13);
    let configured = projection_writer_budget(90, 100, 13);
    let refused = projection_writer_budget(90, 80, 81);
    let capped = projection_writer_budget(90_000_000, 80_000_000, 13);
    assert(reserved == Some(67) && configured == Some(77) && refused.is_none() && capped == Some(33_554_432)); // checks projection_writer_budget_rule as aggregate_writer_writer_budget with aggregate_projection_writer_client::projection_budget_is_the_smaller_limit_less_stored_bytes in report_projection_writer_boundary::projection_counts_and_byte_charges_include_every_source
}

pub fn the_optional_family_drop_order_preserves_ranked_results_later() {
    let families = projection_optional_omit_order();
    assert(families@[0]@ == "chart_explicit_owner"@ && families@[1]@ == "owner_allocation"@ // checks projection_optional_omit_order_rule as aggregate_writer_optional_omit_order with aggregate_projection_writer_client::the_optional_family_drop_order_preserves_ranked_results_later in report_projection_writer_boundary::projection_optional_families_stay_authority_scoped_and_omit_in_order
        && families@[2]@ == "chart_sandbox"@ && families@[3]@ == "chart_owner"@);
}

pub fn owner_families_require_administrator_authority_and_keep_their_deadlines() {
    let member = projection_optional_work(false);
    let admin = projection_optional_work(true);
    assert(member@[0].allowed && member@[0].seconds == 20 && !member@[1].allowed && !member@[2].allowed // checks projection_optional_work_rule as aggregate_writer_optional_work with aggregate_projection_writer_client::owner_families_require_administrator_authority_and_keep_their_deadlines in report_projection_writer_boundary::projection_optional_families_stay_authority_scoped_and_omit_in_order
        && admin@[1].allowed && admin@[1].seconds == 2 && admin@[2].allowed && admin@[2].seconds == 10);
}

pub fn serialized_manifest_document_limit_includes_the_exact_boundary() {
    let equal = projection_manifest_size(15_728_640);
    let over = projection_manifest_size(15_728_641);
    assert(equal && !over); // checks projection_manifest_size_rule as aggregate_writer_manifest_size with aggregate_projection_writer_client::serialized_manifest_document_limit_includes_the_exact_boundary in report_projection_writer_boundary::projection_publication_requires_the_original_generation_and_manifest
}

pub fn projection_readback_requires_the_same_generation_and_manifest() {
    let same = projection_readback(ProjectionReadPath::Transaction, Some(ProjectionRetainedMarker {
        generation: Some(Some(7)), manifest_equal: Some(Some(true)),
    }), 7);
    let changed = projection_readback(ProjectionReadPath::Transaction, Some(ProjectionRetainedMarker {
        generation: Some(Some(7)), manifest_equal: Some(Some(false)),
    }), 7);
    let pending = projection_readback(ProjectionReadPath::Majority, Some(ProjectionRetainedMarker {
        generation: None, manifest_equal: None,
    }), 7);
    let partial = projection_readback(ProjectionReadPath::Majority, Some(ProjectionRetainedMarker {
        generation: None, manifest_equal: Some(None),
    }), 7);
    let missing = projection_readback(ProjectionReadPath::Transaction, None, 7);
    assert(same is Confirmed && changed is Unavailable && pending is Wait // checks projection_readback_rule as aggregate_writer_readback with aggregate_projection_writer_client::projection_readback_requires_the_same_generation_and_manifest in report_projection_writer_boundary::projection_publication_requires_the_original_generation_and_manifest
        && partial is NotPublished && missing is Unavailable);
}

pub fn projection_counts_refuse_missing_extra_and_unsigned_overflow() {
    let matched = projection_source_count(3, 3);
    let short = projection_source_count(2, 3);
    let extra = projection_source_count(4, 3);
    let overflow = projection_source_count(u64::MAX, -1);
    assert(matched && !short && !extra && !overflow); // checks projection_source_count_rule as aggregate_writer_source_count with aggregate_projection_writer_client::projection_counts_refuse_missing_extra_and_unsigned_overflow in report_projection_writer_boundary::projection_counts_and_byte_charges_include_every_source
}

pub fn projection_publication_keeps_generation_and_both_source_counts() {
    let plan = projection_publication("report", 3, 7, 9, 10, 100);
    let overflow = projection_publication("report", 3, 7, 9, 1, i64::MIN);
    assert((plan matches Some(write) && write.report_id@ == "report"@ // checks projection_publication_rule as aggregate_writer_publication with aggregate_projection_writer_client::projection_publication_keeps_generation_and_both_source_counts in report_projection_writer_boundary::projection_publication_requires_the_original_generation_and_manifest
        && write.generation == 3 && write.rows == 7 && write.charts == 9
        && write.charge == 10 && write.room == 90) && overflow.is_none());
}

pub fn projection_page_bytes_include_all_pages_and_refuse_signed_overflow() {
    let mixed = projection_page_bytes(&[7, 0, 23, 9]);
    let empty = projection_page_bytes(&[]);
    let overflow = projection_page_bytes(&[i64::MAX as u64, 1]);
    assert(mixed == Some(39) && empty == Some(0) && overflow.is_none()) by { // checks projection_page_bytes_rule as aggregate_writer_page_bytes with aggregate_projection_writer_client::projection_page_bytes_include_all_pages_and_refuse_signed_overflow in report_projection_writer_boundary::projection_counts_and_byte_charges_include_every_source
        reveal_with_fuel(projection_prefix_bytes, 6);
    }
}

pub fn contributor_row_preserves_the_actual_owner_and_original_kind() {
    let row = projection_contributor("usage owner");
    assert(row.owner@ == "usage owner"@ && row.kind@ == "contributor"@ // checks projection_contributor_rule as aggregate_writer_contributor with aggregate_projection_writer_client::contributor_row_preserves_the_actual_owner_and_original_kind in report_projection_writer_boundary::projection_scope_checks_the_actual_owner_admin_and_sandbox_across_all_entries
        && row.metric == 0 && row.chunk == 0);
}

pub fn manifest_charge_removes_only_the_bson_document_overhead() {
    let charge = projection_embedded_charge(33, 14);
    let malformed = projection_embedded_charge(33, 4);
    let oversized = projection_embedded_charge(33, u64::MAX);
    let overflow = projection_embedded_charge(i64::MAX, 6);
    assert((charge matches ProjectionCharge::Exact(42)) && malformed is InvalidEncoding // checks projection_embedded_charge_rule as aggregate_writer_embedded_charge with aggregate_projection_writer_client::manifest_charge_removes_only_the_bson_document_overhead in report_projection_writer_boundary::projection_counts_and_byte_charges_include_every_source
        && oversized is InvalidEncoding && overflow is Busy);
}

pub fn manifest_charge_must_fit_the_available_raw_budget() {
    let exact = projection_charge_fits(50, 50);
    let over = projection_charge_fits(51, 50);
    let signed = projection_charge_fits(-1, 50);
    assert(exact && !over && !signed); // checks projection_charge_fits_rule as aggregate_writer_charge_fits with aggregate_projection_writer_client::manifest_charge_must_fit_the_available_raw_budget in report_projection_writer_boundary::projection_counts_and_byte_charges_include_every_source
}

pub fn manifest_fallback_moves_to_the_next_original_optional_family() {
    let publish = projection_manifest_action(Some(50), 50, 3, 0);
    let empty = projection_manifest_action(Some(0), 50, 0, 0);
    let second = projection_manifest_action(Some(51), 50, 3, 1);
    let exhausted = projection_manifest_action(None, 50, 3, 4);
    assert(publish == ProjectionManifestAction::Publish(50) && empty is Empty // checks projection_manifest_action_rule as aggregate_writer_manifest_action with aggregate_projection_writer_client::manifest_fallback_moves_to_the_next_original_optional_family in report_projection_writer_boundary::projection_optional_families_stay_authority_scoped_and_omit_in_order
        && (second matches ProjectionManifestAction::Omit { family, next }
            && family@ == "owner_allocation"@ && next == 2)
        && exhausted is Exhausted);
}

pub fn removing_one_optional_family_preserves_all_other_tags() {
    let matched = projection_keep_family(Some("owner_allocation"), "owner_allocation");
    let other = projection_keep_family(Some("chart_owner"), "owner_allocation");
    let malformed = projection_keep_family(None, "owner_allocation");
    assert(!matched && other && malformed); // checks projection_keep_family_rule as aggregate_writer_keep_family with aggregate_projection_writer_client::removing_one_optional_family_preserves_all_other_tags in report_projection_writer_boundary::projection_optional_families_stay_authority_scoped_and_omit_in_order
}

pub fn optional_family_allows_only_completed_work_and_skips_only_budget_pressure() {
    let completed = projection_family_action(Ok(()));
    let busy = projection_family_action(Err(MetricsError::Busy));
    let denied = projection_family_action(Err(MetricsError::Forbidden));
    assert(completed is Append && busy is Skip // checks projection_family_action_rule as aggregate_writer_family_action with aggregate_projection_writer_client::optional_family_allows_only_completed_work_and_skips_only_budget_pressure in report_projection_writer_boundary::projection_optional_families_stay_authority_scoped_and_omit_in_order
        && denied matches ProjectionFamilyAction::Return(MetricsError::Forbidden));
}

pub fn absent_projection_write_reads_back_before_confirming() {
    let missing = projection_write_needs_readback(0);
    let changed = projection_write_needs_readback(1);
    assert(missing && !changed); // checks projection_write_needs_readback_rule as aggregate_writer_write_needs_readback with aggregate_projection_writer_client::absent_projection_write_reads_back_before_confirming in report_projection_writer_boundary::projection_publication_requires_the_original_generation_and_manifest
}

pub fn projection_counts_check_rows_before_charts_without_swapping_counts() {
    let checks = projection_source_checks(7, 9);
    assert(checks@[0].target is Rows && checks@[0].expected == 7 // checks projection_source_checks_rule as aggregate_writer_source_checks with aggregate_projection_writer_client::projection_counts_check_rows_before_charts_without_swapping_counts in report_projection_writer_boundary::projection_counts_and_byte_charges_include_every_source
        && checks@[1].target is Charts && checks@[1].expected == 9);
}

pub fn projection_scope_accepts_a_match_at_either_end_and_respects_switch_and_admin() {
    let request = ProjectionScope { principal: "person", admin: false, sandbox: Some("kept") };
    let early_scopes = [
        ProjectionScope { principal: "person", admin: false, sandbox: None },
        ProjectionScope { principal: "other", admin: false, sandbox: Some("kept") },
    ];
    let late_scopes = [
        ProjectionScope { principal: "person", admin: false, sandbox: Some("foreign") },
        ProjectionScope { principal: "person", admin: false, sandbox: Some("kept") },
    ];
    let early = projection_scope_allowed(true, &early_scopes, &request);
    let late = projection_scope_allowed(true, &late_scopes, &request);
    let wrong_role = projection_scope_allowed(true, &[
        ProjectionScope { principal: "person", admin: true, sandbox: Some("kept") },
    ], &request);
    let disabled = projection_scope_allowed(false, &[
        ProjectionScope { principal: "person", admin: false, sandbox: Some("kept") },
    ], &request);
    proof {
        assert(projection_scope_matches(&early_scopes@[0], &request));
        assert(projection_scope_matches(&late_scopes@[1], &request));
        assert(exists |i: int| 0 <= i < early_scopes.len()
            && #[trigger] projection_scope_matches(&early_scopes@[i], &request));
        assert(exists |i: int| 0 <= i < late_scopes.len()
            && #[trigger] projection_scope_matches(&late_scopes@[i], &request));
    }
    assert(early && late && !wrong_role && !disabled); // checks projection_scope_allowed_rule as aggregate_writer_scope_allowed with aggregate_projection_writer_client::projection_scope_accepts_a_match_at_either_end_and_respects_switch_and_admin in report_projection_writer_boundary::projection_scope_checks_the_actual_owner_admin_and_sandbox_across_all_entries
}

}
