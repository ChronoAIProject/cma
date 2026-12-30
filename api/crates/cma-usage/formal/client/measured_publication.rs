use cma_usage::{self as usage, usage_export::EvidenceError};
use vstd::prelude::*;

verus! {

fn check_measured_revision() {
    let initial = usage::measured_revision(None);
    assert(initial == Ok(1)); // checks revision_rule as export_measured_revision with check_measured_revision in measured_usage::measured_publication_preserves_predecessor_and_hold
    let last = usage::measured_revision(Some(9_223_372_036_854_775_806));
    let full = usage::measured_revision(Some(9_223_372_036_854_775_807));
    assert(last == Ok(9_223_372_036_854_775_807) && full == Err(EvidenceError::Corrupt));
}

fn check_publication_hold() {
    let immutable = usage::publication_hold(Some("earlier"), true, true);
    assert(immutable matches Some(reason) && reason@ == "immutable_resource_conflict"@); // checks publication_hold_rule as export_publication_hold with check_publication_hold in measured_usage::measured_publication_preserves_predecessor_and_hold
    let prior = usage::publication_hold(Some("earlier"), true, false);
    let conflict = usage::publication_hold(None, true, false);
    let no_hold = usage::publication_hold(None, false, false);
    assert(prior matches Some(reason) && reason@ == "earlier"@);
    assert(conflict matches Some(reason) && reason@ == "physical_attribution_conflict"@);
    assert(no_hold.is_none());
}

fn check_manifest_size() {
    let exact = usage::manifest_size_allowed(4_194_304);
    assert(exact); // checks manifest_size_rule as export_manifest_size with check_manifest_size in measured_usage::measured_publication_preserves_predecessor_and_hold
    let too_large = usage::manifest_size_allowed(4_194_305);
    assert(!too_large);
}

fn check_refresh_decision() {
    let first = usage::refresh_decision(false, false, false, false);
    let missing = usage::refresh_decision(true, false, false, false);
    let incomplete = usage::refresh_decision(true, true, false, false);
    assert(incomplete matches Ok(usage::RefreshDecision::MissingSource)); // checks refresh_decision_rule as export_refresh_decision with check_refresh_decision in measured_usage::measured_publication_preserves_predecessor_and_hold
    let invalid = usage::refresh_decision(true, true, true, false);
    let compare = usage::refresh_decision(true, true, true, true);
    assert(first matches Ok(usage::RefreshDecision::First));
    assert(missing matches Err(EvidenceError::Corrupt));
    assert(invalid matches Err(EvidenceError::Corrupt));
    assert(compare matches Ok(usage::RefreshDecision::CompareEvidence));
}

fn check_retained_manifest() {
    let bound = usage::retained_manifest_matches(1, true, 120, 120, 120, [true; 8]);
    assert(bound); // checks retained_manifest_rule as export_retained_manifest with check_retained_manifest in measured_usage::measured_publication_preserves_predecessor_and_hold
    let held = usage::retained_manifest_matches(1, false, 120, 120, 120, [true; 8]);
    let different_epoch = usage::retained_manifest_matches(
        1, true, 120, 120, 120, [true, true, false, true, true, true, true, true],
    );
    let wrong_minute = usage::retained_manifest_matches(1, true, 120, 120, 180, [true; 8]);
    assert(!held && !different_epoch && !wrong_minute);
}

fn check_metric_refresh() {
    let regressed = usage::metric_retains_evidence(12, 11, false, true);
    assert(!regressed); // checks metric_refresh_rule as export_metric_refresh with check_metric_refresh in measured_usage::measured_publication_preserves_predecessor_and_hold
    let support_lost = usage::metric_retains_evidence(12, 12, true, false);
    let exact = usage::metric_retains_evidence(12, 12, true, true);
    let never_measured = usage::metric_retains_evidence(0, 0, false, false);
    assert(!support_lost && exact && never_measured);
}

fn check_binding_revocation() {
    let advanced = usage::binding_revokes_evidence(true, 4, 5, true);
    assert(advanced); // checks binding_revocation_rule as export_binding_revocation with check_binding_revocation in measured_usage::measured_publication_preserves_predecessor_and_hold
    let equal = usage::binding_revokes_evidence(true, 4, 4, true);
    let foreign = usage::binding_revokes_evidence(false, 4, 5, true);
    let retained = usage::binding_revokes_evidence(true, 4, 5, false);
    assert(!equal && !foreign && !retained);
}

fn check_bridge_bounds() {
    let overlap = usage::bridge_bounds(usage::Range { from: 10, to: 28 }, usage::Range { from: 12, to: 20 });
    assert(overlap.from == 12 && overlap.to == 20); // checks bridge_bounds_rule as export_bridge_bounds with check_bridge_bounds in measured_usage::measured_input_projects_verified_bridge_and_observation_range
    let separate = usage::bridge_bounds(usage::Range { from: 10, to: 11 }, usage::Range { from: 12, to: 20 });
    assert(separate.from == 12 && separate.to == 12);
}

fn check_extend_support() {
    let adjacent = usage::extend_support(12, usage::Range { from: 12, to: 20 });
    assert(adjacent == Some(20)); // checks extend_support_rule as export_extend_support with check_extend_support in measured_usage::measured_input_projects_verified_bridge_and_observation_range
    let gap = usage::extend_support(12, usage::Range { from: 13, to: 20 });
    let interior = usage::extend_support(12, usage::Range { from: 4, to: 8 });
    assert(gap.is_none() && interior == Some(12));
}

fn check_observation_range() {
    let first = usage::observation_range(60);
    assert(first.from == 0 && first.to == 240); // checks observation_range_rule as export_observation_range with check_observation_range in measured_usage::measured_input_projects_verified_bridge_and_observation_range
    let later = usage::observation_range(180);
    assert(later.from == 60 && later.to == 360);
}

fn check_bridge_action() {
    let foreign = usage::binding_bridge_action(true, false, true);
    assert(foreign is KeepForeign); // checks binding_bridge_rule as export_binding_bridge with check_bridge_action in measured_usage::measured_input_projects_verified_bridge_and_observation_range
    let incomplete = usage::binding_bridge_action(true, true, false);
    let matched = usage::binding_bridge_action(true, true, true);
    assert(incomplete is WithdrawAttribution && matched is UseSegments);
}

fn check_assignment_matches() {
    let assigned = usage::assignment_matches([true; 14]);
    assert(assigned); // checks assignment_matches_rule as export_assignment_matches with check_assignment_matches in measured_usage::measured_input_projects_verified_bridge_and_observation_range
    let changed = usage::assignment_matches([
        true, true, true, true, true, true, true, true,
        true, true, true, true, true, false,
    ]);
    assert(!changed);
}

}
