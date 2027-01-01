use cma::store::account_erasure::barrier_rules::{
    completed_drain_receipt, drain_deadline, drain_observation, drain_optional_evidence_matches,
    drain_reinstall, drain_start, drain_window_matches, erasure_fence_plan, DrainReceipt, DrainStart,
    DrainWindow, DrainWindowEvidence,
};
use vstd::prelude::*;

verus! {

fn fence_plan_uses_exact_scalar_catalog_owner_and_literal_cohort() {
    let cohort: &[&str] = &["first", "$owner", "last"];
    let plan = erasure_fence_plan(cohort);
    assert(plan.owner_field@ == "owner"@ && plan.owner_expression@ == "$owner"@ && plan.owner_type@ == "string"@ && plan.collation@ == "simple"@ && plan.cohort@ =~= cohort@ && plan.collections@[0]@ == "agent_profiles"@ && plan.collections@[4]@ == "trigger_definition_revisions"@); // checks erasure_fence_plan_rule with fence_plan_uses_exact_scalar_catalog_owner_and_literal_cohort in store::account_erasure::barrier::fence_filter_requires_a_whole_string_in_the_literal_cohort
}

fn drain_start_keeps_completed_and_existing_cursors() {
    let retained = drain_start(true, true);
    let needs_start = drain_start(false, false);
    let observing = drain_start(false, true);
    assert(retained is Complete && needs_start is Install && observing is Observe); // checks drain_start_rule with drain_start_keeps_completed_and_existing_cursors in store::account_erasure::barrier::drain_cursor_checks_exact_deadline_and_reinstall
}

fn drain_deadline_keeps_units_and_both_overflow_checks() {
    let deadline = drain_deadline(5, 2);
    let zero = drain_deadline(-1, 0);
    let addition = drain_deadline(i64::MAX - 999, 1);
    let duration = drain_deadline(i64::MIN, (i64::MAX / 1000) as u64 + 1);
    assert(deadline == Some(2005i64) && zero == Some(-1i64) && addition.is_none() && duration.is_none()); // checks drain_deadline_rule with drain_deadline_keeps_units_and_both_overflow_checks in store::account_erasure::barrier::drain_cursor_checks_exact_deadline_and_reinstall
}

fn drain_observation_admits_equality_and_keeps_the_observed_time() {
    let earlier = drain_observation(Some(2005), 2004);
    let equal = drain_observation(Some(2005), 2005);
    let later = drain_observation(Some(2005), 2006);
    let missing = drain_observation(None, 2005);
    assert(earlier.is_none() && equal == Some(2005) && later == Some(2006) && missing == Some(2005)); // checks drain_observation_rule with drain_observation_admits_equality_and_keeps_the_observed_time in store::account_erasure::barrier::drain_cursor_checks_exact_deadline_and_reinstall
}

fn drain_reinstall_requires_the_actual_zero_change_result() {
    let clear = drain_reinstall(2005, 0);
    let changed = drain_reinstall(2005, 1);
    assert(clear == Some(2005) && changed.is_none()); // checks drain_reinstall_rule with drain_reinstall_requires_the_actual_zero_change_result in store::account_erasure::barrier::drain_cursor_checks_exact_deadline_and_reinstall
}

fn drain_optional_evidence_distinguishes_absence_and_changed_text() {
    let same = drain_optional_evidence_matches(Some("evidence"), Some("evidence"));
    let absent = drain_optional_evidence_matches(None, None);
    let different = drain_optional_evidence_matches(Some("old"), Some("new"));
    let removed = drain_optional_evidence_matches(Some("evidence"), None);
    assert(same && absent && !different && !removed); // checks drain_optional_evidence_matches_rule with drain_optional_evidence_distinguishes_absence_and_changed_text in store::account_erasure::executor::checkpoint::tests::saved_qualification_requires_every_field
}

fn drain_window_keeps_only_equal_qualification() {
    let legacy = drain_window_matches(DrainWindow { record: None, bound: 120 }, DrainWindow { record: Some(DrainWindowEvidence { cohort: "deployment/db", evidence: "drain", lifetime: 60, finality: 120, execution: None, sandbox: None }), bound: 120 });
    let same = drain_window_matches(
        DrainWindow { record: Some(DrainWindowEvidence { cohort: "deployment/db", evidence: "drain", lifetime: 60, finality: 120, execution: Some("execution"), sandbox: Some("sandbox") }), bound: 120 },
        DrainWindow { record: Some(DrainWindowEvidence { cohort: "deployment/db", evidence: "drain", lifetime: 60, finality: 120, execution: Some("execution"), sandbox: Some("sandbox") }), bound: 120 },
    );
    let changed = drain_window_matches(
        DrainWindow { record: Some(DrainWindowEvidence { cohort: "deployment/db", evidence: "drain", lifetime: 60, finality: 120, execution: Some("execution"), sandbox: Some("old") }), bound: 120 },
        DrainWindow { record: Some(DrainWindowEvidence { cohort: "deployment/db", evidence: "drain", lifetime: 60, finality: 120, execution: Some("execution"), sandbox: Some("new") }), bound: 120 },
    );
    let changed_bound = drain_window_matches(DrainWindow { record: None, bound: 120 }, DrainWindow { record: None, bound: 240 });
    assert(!legacy && same && !changed && !changed_bound); // checks drain_window_matches_rule with drain_window_keeps_only_equal_qualification in store::account_erasure::executor::checkpoint::tests::saved_qualification_requires_every_field
}

fn completed_drain_receipt_preserves_the_actual_reached_time() {
    let early = completed_drain_receipt(false, Some(5), Some(2), Some(2040));
    let missing = completed_drain_receipt(true, Some(5), Some(2), None);
    let overflow = completed_drain_receipt(true, Some(i64::MAX - 999), Some(1), Some(i64::MAX));
    let receipt = completed_drain_receipt(true, Some(5), Some(2), Some(2040));
    assert(early.is_none() && missing.is_none() && overflow.is_none() && receipt == Some(DrainReceipt { started_at_ms: 5, deadline_at_ms: 2005, reached_at_ms: 2040, qualified_ms: 2000 })); // checks completed_drain_receipt_rule with completed_drain_receipt_preserves_the_actual_reached_time in store::account_erasure::executor::checkpoint::tests::completed_drain_receipt_uses_saved_observations
}

}
