use cma_usage::{measured_completeness_subject, measured_newer_mapping_hold, MeasuredCompletenessSubject};
use vstd::prelude::*;

verus! {

fn check_measured_completeness_subject() {
    let wrong_owner = MeasuredCompletenessSubject { epoch: "epoch", owner: "other", sandbox: "sandbox" };
    let expected = MeasuredCompletenessSubject { epoch: "epoch", owner: "owner", sandbox: "sandbox" };
    let result = measured_completeness_subject(wrong_owner, expected);
    assert(!result); // checks measured_completeness_subject_rule as export_measured_completeness_subject with check_measured_completeness_subject in measured_usage::measured_completeness_preserves_source_scope_and_newer_holds
    let left = MeasuredCompletenessSubject { epoch: "epoch", owner: "owner", sandbox: "sandbox" };
    let right = MeasuredCompletenessSubject { epoch: "epoch", owner: "owner", sandbox: "sandbox" };
    assert(measured_completeness_subject(left, right));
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

}
