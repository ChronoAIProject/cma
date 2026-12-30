use cma_usage::{
    measured_completeness_subject, measured_contribution_coverage, measured_newer_mapping_hold,
    sandbox_usage_evidence::MeasuredQuality, MeasuredCompletenessSubject,
};
use vstd::prelude::*;

verus! {

fn check_measured_completeness_subject() {
    let wrong_owner = MeasuredCompletenessSubject { epoch: "epoch", owner: "other", sandbox: "sandbox" };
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
    let zero = measured_contribution_coverage(MeasuredQuality::Observed, Some("0"));
    assert(zero is ObservedZero); // checks measured_contribution_coverage_rule as export_measured_contribution_coverage with check_measured_contribution_coverage in measured_usage::measured_contribution_coverage_preserves_wire_quality
    let padded = measured_contribution_coverage(MeasuredQuality::Observed, Some("00"));
    let missing = measured_contribution_coverage(MeasuredQuality::Observed, None);
    let partial = measured_contribution_coverage(MeasuredQuality::Partial, Some("0"));
    let estimated = measured_contribution_coverage(MeasuredQuality::Estimated, Some("0"));
    let absent = measured_contribution_coverage(MeasuredQuality::Missing, Some("0"));
    assert(padded is Observed && missing is Observed && partial is Partial);
    assert(estimated is Estimated && absent is Missing);
}

}
