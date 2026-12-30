use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn measured_completeness_subject_rule(
    retained: MeasuredCompletenessSubject<'_>, expected: MeasuredCompletenessSubject<'_>, allowed: bool,
) -> bool {
    let retained_subject = (retained.epoch.spec_bytes(), retained.owner.spec_bytes(), retained.sandbox.spec_bytes());
    let expected_subject = (expected.epoch.spec_bytes(), expected.owner.spec_bytes(), expected.sandbox.spec_bytes());
    allowed <==> retained_subject == expected_subject
}

pub open spec fn measured_newer_mapping_hold_rule(
    held: bool, retained: Option<u64>, candidate: i64, retry: bool,
) -> bool {
    let later = retained matches Some(revision) && revision > candidate as u64;
    !retry <==> !held || !later
}

}
