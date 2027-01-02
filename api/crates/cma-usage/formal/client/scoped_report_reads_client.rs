use cma_usage::{report_read_rules::*, sandbox_metrics::{GroupBy}};
use vstd::prelude::*;

verus! {

pub fn member_accepts_absent_live_row_but_requires_the_actual_owner_if_present() {
    let missing = report_live_owner(false, "owner", None);
    let matching = report_live_owner(false, "owner", Some(Some("owner")));
    let foreign = report_live_owner(false, "owner", Some(Some("foreign")));
    let malformed = report_live_owner(false, "owner", Some(None));
    let operator = report_live_owner(true, "operator", Some(None));
    assert(missing && matching && !foreign && !malformed && operator); // checks report_live_owner_rule as report_live_owner with scoped_report_reads_client::member_accepts_absent_live_row_but_requires_the_actual_owner_if_present in scoped_report_reads_boundary::scoped_rows_bind_the_actual_owner_and_agent
}

pub fn member_lookup_filters_by_its_actual_principal() {
    let member = report_scope_owner("actual-owner", false);
    let operator = report_scope_owner("operator", true);
    assert((member matches Some(owner) && owner@ == "actual-owner"@) && operator.is_none()); // checks report_scope_owner_rule as report_scope_owner with scoped_report_reads_client::member_lookup_filters_by_its_actual_principal in scoped_report_reads_boundary::scoped_rows_bind_the_actual_owner_and_agent
}

pub fn an_agent_moved_out_of_the_pinned_sandbox_is_refused() {
    let same = report_agent_pin(Some("original"), "original");
    let moved = report_agent_pin(Some("original"), "other");
    let absent = report_agent_pin(None, "original");
    assert(same && !moved && !absent); // checks report_agent_pin_rule as report_agent_pin with scoped_report_reads_client::an_agent_moved_out_of_the_pinned_sandbox_is_refused in scoped_report_reads_boundary::scoped_rows_bind_the_actual_owner_and_agent
}

pub fn chart_selection_preserves_ranked_families_and_explicit_sandbox_verification() {
    let ranked = report_chart_route(GroupBy::Sandbox, None, true);
    let explicit = report_chart_route(GroupBy::Sandbox, Some("sandbox"), true);
    let ordinary = report_chart_route(GroupBy::Sandbox, Some("sandbox"), false);
    assert(ranked matches ReportChartRoute::Family(ReportChartFamily::RankedSandbox) // checks report_chart_route_rule as report_chart_route with scoped_report_reads_client::chart_selection_preserves_ranked_families_and_explicit_sandbox_verification in scoped_report_reads_boundary::scoped_series_preserves_labels_and_ranked_refusal
        && explicit matches ReportChartRoute::SpecificSandbox { verify_initial: true }
        && ordinary matches ReportChartRoute::SpecificSandbox { verify_initial: false });
}

pub fn a_present_manifest_missing_ranked_data_refuses_before_the_source_path() {
    let missing_rank = report_chart_manifest_read(ReportChartFamily::RankedOwner, Some(false));
    let no_manifest = report_chart_manifest_read(ReportChartFamily::RankedOwner, None);
    let direct = report_chart_manifest_read(ReportChartFamily::ExplicitOwner, Some(false));
    let present = report_chart_manifest_read(ReportChartFamily::Total, Some(true));
    assert(missing_rank is Busy && no_manifest is Source && direct is Source && present is Projection); // checks report_chart_manifest_read_rule as report_chart_manifest_read with scoped_report_reads_client::a_present_manifest_missing_ranked_data_refuses_before_the_source_path in scoped_report_reads_boundary::scoped_series_preserves_labels_and_ranked_refusal
}

pub fn chart_family_names_keep_the_original_storage_identifiers() {
    let ranked = report_chart_family_label(&ReportChartFamily::RankedOwner);
    let explicit = report_chart_family_label(&ReportChartFamily::ExplicitOwner);
    assert(ranked@ == "chart_owner"@ && explicit@ == "chart_explicit_owner"@); // checks report_chart_family_label_rule as report_chart_family_label with scoped_report_reads_client::chart_family_names_keep_the_original_storage_identifiers in scoped_report_reads_boundary::scoped_series_preserves_labels_and_ranked_refusal
}

}
