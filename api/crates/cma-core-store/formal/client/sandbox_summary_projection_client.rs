use cma_core_store::sandbox_summary_projection::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub fn only_literal_true_selects_the_full_reader() {
        let full = summary_uses_full_root(Some(true));
        let light = summary_uses_full_root(Some(false));
        let missing = summary_uses_full_root(None);
        assert(full && !light && !missing); // checks summary_full_root_rule as sandbox-summary-full-root with sandbox_summary_projection_client::only_literal_true_selects_the_full_reader in sandbox_summary_projection::summary_validation_keeps_the_original_projection_limits
    }

    pub fn paused_summary_cannot_claim_a_live_runtime() {
        let paused = SummaryShape {
            revision: 1, name_bytes: 64, has_name: true, max_workspaces: 16, max_agents: 1,
            status: SandboxStatus::Paused, has_failure: false, has_runtime: false, has_retired_at: false,
        };
        let allowed = summary_shape_allowed(paused);
        let runtime = summary_shape_allowed(SummaryShape { has_runtime: true, ..paused });
        let name = summary_shape_allowed(SummaryShape { name_bytes: 65, ..paused });
        assert(allowed && !runtime && !name); // checks summary_shape_rule as sandbox-summary-shape with sandbox_summary_projection_client::paused_summary_cannot_claim_a_live_runtime in sandbox_summary_projection::summary_validation_keeps_the_original_projection_limits
    }

    pub fn absent_field_does_not_supply_explicit_null() {
        let null = summary_nullable_matches(SummaryMirror::Null, None);
        let missing = summary_nullable_matches(SummaryMirror::Unusable, None);
        let exact = summary_nullable_matches(SummaryMirror::Text("v4"), Some("v4"));
        let other = summary_nullable_matches(SummaryMirror::Text("v5"), Some("v4"));
        assert(null && !missing && exact && !other); // checks summary_nullable_rule as sandbox-summary-nullable with sandbox_summary_projection_client::absent_field_does_not_supply_explicit_null in sandbox_summary_projection::summary_validation_keeps_the_original_projection_limits
    }

    pub fn lease_requires_work_pending() {
        let idle = summary_pending_matches(Some(false), false);
        let working = summary_pending_matches(Some(true), true);
        let omitted = summary_pending_matches(None, false);
        let inconsistent = summary_pending_matches(Some(false), true);
        assert(idle && working && !omitted && !inconsistent); // checks summary_pending_rule as sandbox-summary-pending with sandbox_summary_projection_client::lease_requires_work_pending in sandbox_summary_projection::summary_validation_keeps_the_original_projection_limits
    }

    pub fn a_projected_sandbox_needs_every_part_of_its_row() {
        let shape = SummaryShape {
            revision: 5, name_bytes: 4, has_name: true, max_workspaces: 4, max_agents: 4,
            status: SandboxStatus::Active, has_failure: false, has_runtime: true, has_retired_at: false,
        };
        let row = SummaryRow {
            shape, credential_valid: true, created_at_read: true, update_parked: false,
            expected: ["sbx", "owner", "name", "active", "now", "due"],
            observed: [Some("sbx"), Some("owner"), Some("name"), Some("active"), Some("now"), Some("due")],
            stored_revision: Some(5), runtime_version_agrees: true, retired_at_agrees: true,
            pending: Some(true), has_lease: true, lease_expiry_agrees: true,
        };
        let own = summary_row_accepted(row);
        let unnamed = summary_row_accepted(SummaryRow { shape: SummaryShape { has_name: false, ..shape }, ..row });
        let rotating = summary_row_accepted(SummaryRow { shape: SummaryShape { status: SandboxStatus::Rotating, ..shape }, ..row });
        let credential = summary_row_accepted(SummaryRow { credential_valid: false, ..row });
        let undated = summary_row_accepted(SummaryRow { created_at_read: false, ..row });
        let parked = summary_row_accepted(SummaryRow { update_parked: true, ..row });
        let foreign_owner = summary_row_accepted(SummaryRow {
            observed: [Some("sbx"), Some("other"), Some("name"), Some("active"), Some("now"), Some("due")], ..row });
        let later = summary_row_accepted(SummaryRow { stored_revision: Some(6), ..row });
        let version = summary_row_accepted(SummaryRow { runtime_version_agrees: false, ..row });
        let retired = summary_row_accepted(SummaryRow { retired_at_agrees: false, ..row });
        let settled = summary_row_accepted(SummaryRow { pending: Some(false), ..row });
        let expiry = summary_row_accepted(SummaryRow { lease_expiry_agrees: false, ..row });
        assert(own && !unnamed && !rotating && !credential && !undated && !parked && !foreign_owner && !later && !version && !retired && !settled && !expiry); // checks summary_row_rule with sandbox_summary_projection_client::a_projected_sandbox_needs_every_part_of_its_row in sandbox_summary_projection::a_projected_sandbox_needs_every_part_of_its_row
    }
}
