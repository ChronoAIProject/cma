use cma_usage::{
    measured_hold_coordinates, measured_statement_coordinates, usage_export::EvidenceError,
    measured_completeness_subject, measured_contribution_binding, measured_contribution_coverage,
    measured_contribution_support, measured_newer_mapping_hold, sandbox_metrics::{BindingKind, ProofStatus, Range},
    sandbox_usage_evidence::MeasuredQuality, MeasuredCompletenessSubject,
};
use vstd::prelude::*;

verus! {

fn check_measured_completeness_subject() {
    proof { reveal_strlit(""); reveal_strlit("owner"); }
    let wrong_owner = MeasuredCompletenessSubject { epoch: "epoch", owner: "", sandbox: "sandbox" };
    let expected = MeasuredCompletenessSubject { epoch: "epoch", owner: "owner", sandbox: "sandbox" };
    let result = measured_completeness_subject(wrong_owner, expected);
    assert(!result); // checks measured_completeness_subject_rule as export_measured_completeness_subject with check_measured_completeness_subject in measured_usage::measured_completeness_preserves_source_scope_and_newer_holds
    let left = MeasuredCompletenessSubject { epoch: "epoch", owner: "owner", sandbox: "sandbox" };
    let right = MeasuredCompletenessSubject { epoch: "epoch", owner: "owner", sandbox: "sandbox" };
    let matching = measured_completeness_subject(left, right);
    assert(matching);
}

fn check_measured_newer_mapping_hold() {
    let equal = measured_newer_mapping_hold(true, Some(7), 7);
    assert(!equal); // checks measured_newer_mapping_hold_rule as export_measured_newer_mapping_hold with check_measured_newer_mapping_hold in measured_usage::measured_completeness_preserves_source_scope_and_newer_holds
    let later = measured_newer_mapping_hold(true, Some(8), 7);
    let no_hold = measured_newer_mapping_hold(false, Some(8), 7);
    let no_revision = measured_newer_mapping_hold(true, None, 7);
    let signed_wrap = measured_newer_mapping_hold(true, Some(u64::MAX), -1);
    assert(later && !no_hold && !no_revision && !signed_wrap);
}

fn check_measured_contribution_coverage() {
    proof { reveal_strlit("0"); reveal_strlit(""); }
    let zero = measured_contribution_coverage(MeasuredQuality::Observed, Some("0"));
    assert(zero is ObservedZero); // checks measured_contribution_coverage_rule as export_measured_contribution_coverage with check_measured_contribution_coverage in measured_usage::measured_contribution_coverage_preserves_wire_quality
    let empty = measured_contribution_coverage(MeasuredQuality::Observed, Some(""));
    let missing = measured_contribution_coverage(MeasuredQuality::Observed, None);
    let partial = measured_contribution_coverage(MeasuredQuality::Partial, Some("0"));
    let estimated = measured_contribution_coverage(MeasuredQuality::Estimated, Some("0"));
    let absent = measured_contribution_coverage(MeasuredQuality::Missing, Some("0"));
    assert(empty is Observed);
    assert(missing is Observed && partial is Partial);
    assert(estimated is Estimated && absent is Missing);
}

fn check_measured_contribution_binding() {
    proof { reveal_strlit(""); reveal_strlit("owner"); }
    let foreign = measured_contribution_binding(BindingKind::Home, BindingKind::Home, ("box", ""), ("box", "owner"));
    assert(!foreign); // checks measured_contribution_binding_rule as export_measured_contribution_binding with check_measured_contribution_binding in measured_usage::measured_contribution_bindings_preserve_scope_and_support
    let wrong_kind = measured_contribution_binding(BindingKind::Compute, BindingKind::Home, ("box", "owner"), ("box", "owner"));
    let exact = measured_contribution_binding(BindingKind::Home, BindingKind::Home, ("box", "owner"), ("box", "owner"));
    assert(!wrong_kind && exact);
}

fn check_measured_contribution_support() {
    let original = Range { from: 110, to: 160 };
    let bucket = Range { from: 120, to: 180 };
    let unverified = measured_contribution_support(ProofStatus::Unattributed, original, bucket);
    assert(unverified.is_none()); // checks measured_contribution_support_rule as export_measured_contribution_support with check_measured_contribution_support in measured_usage::measured_contribution_bindings_preserve_scope_and_support
    let accepted = measured_contribution_support(ProofStatus::Verified, original, bucket);
    assert(accepted matches Some(clipped) && clipped.from == 120 && clipped.to == 160);
    let adjacent = measured_contribution_support(ProofStatus::Verified, Range { from: 90, to: 120 }, bucket);
    assert(adjacent.is_none());
}

fn check_measured_hold_coordinates() {
    let ignored = measured_hold_coordinates(None, -1);
    assert(ignored matches Ok(None)); // checks measured_hold_coordinates_rule as export_measured_hold_coordinates with check_measured_hold_coordinates in measured_usage::measured_staging_preserves_statement_coordinates
    let corrupt = measured_hold_coordinates(Some("binding_rejected"), -1);
    assert(corrupt matches Err(EvidenceError::Corrupt));
    let accepted = measured_hold_coordinates(Some("binding_rejected"), 7);
    assert(accepted matches Ok(Some(update)) && update.mapping_revision == 7
        && update.reason@ == "binding_rejected"@);
}

fn check_measured_statement_coordinates() {
    let absent = measured_statement_coordinates(7, None);
    assert(absent matches Err(EvidenceError::Corrupt)); // checks measured_statement_coordinates_rule as export_measured_statement_coordinates with check_measured_statement_coordinates in measured_usage::measured_staging_preserves_statement_coordinates
    let corrupt = measured_statement_coordinates(-1, Some("stored-digest"));
    assert(corrupt matches Err(EvidenceError::Corrupt));
    let accepted = measured_statement_coordinates(7, Some("stored-digest"));
    assert(accepted matches Ok(position) && position.mapping_revision == 7
        && position.previous_digest@ == "stored-digest"@);
}

}
