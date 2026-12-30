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
    let threshold = if candidate < 0 { candidate as int + u64::MAX as int + 1 } else { candidate as int };
    let later = retained matches Some(revision) && revision as int > threshold;
    !retry <==> !held || !later
}

pub open spec fn measured_contribution_coverage_rule(
    quality: MeasuredQuality, quantity: Option<&str>, result: Coverage,
) -> bool {
    let exact_zero = quantity matches Some(text) && text.spec_bytes() == "0".spec_bytes();
    match result {
        Coverage::ObservedZero => quality is Observed && exact_zero,
        Coverage::Observed => quality is Observed && !exact_zero,
        Coverage::Partial => quality is Partial,
        Coverage::Missing => quality is Missing,
        Coverage::Estimated => quality is Estimated,
        Coverage::Unresolved => false,
    }
}

pub open spec fn measured_contribution_binding_rule(
    actual_kind: BindingKind, expected_kind: BindingKind, binding: (&str, &str), expected: (&str, &str), accepted: bool,
) -> bool {
    let actual = (binding.0.spec_bytes(), binding.1.spec_bytes());
    let intended = (expected.0.spec_bytes(), expected.1.spec_bytes());
    !accepted <==> actual_kind != expected_kind || actual != intended
}

pub open spec fn measured_contribution_support_rule(
    status: ProofStatus, range: Range, bucket: Range, result: Option<Range>,
) -> bool {
    let first = if range.from >= bucket.from { range.from } else { bucket.from };
    let last = if range.to <= bucket.to { range.to } else { bucket.to };
    match result {
        None => !(status is Verified) || first >= last,
        Some(clipped) => status is Verified && first < last && clipped.from == first && clipped.to == last,
    }
}

pub open spec fn measured_hold_coordinates_rule(
    reason: Option<&str>, mapping_revision: i64,
    result: Result<Option<MeasuredHoldCoordinates<'_>>, EvidenceError>,
) -> bool {
    match result {
        Ok(None) => reason.is_none(),
        Ok(Some(hold)) => reason == Some(hold.reason)
            && hold.mapping_revision as int == mapping_revision as int,
        Err(EvidenceError::Corrupt) => reason.is_some() && mapping_revision < 0,
        Err(_) => false,
    }
}

pub open spec fn measured_statement_coordinates_rule(
    mapping_revision: i64, previous_digest: Option<&str>,
    result: Result<MeasuredStatementCoordinates<'_>, EvidenceError>,
) -> bool {
    match result {
        Ok(position) => previous_digest == Some(position.previous_digest)
            && position.mapping_revision as int == mapping_revision as int,
        Err(EvidenceError::Corrupt) => mapping_revision < 0 || previous_digest.is_none(),
        Err(_) => false,
    }
}

}
