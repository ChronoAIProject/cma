verus! {

pub open spec fn measured_claim_conflict(
    own: MeasuredBindingClaim<'_>, other: MeasuredBindingClaim<'_>, sandbox: &str, minute: Range,
) -> bool {
    &&& own.sandbox@ == sandbox@
    &&& own.id@ != other.id@
    &&& own.physical_key@ == other.physical_key@
    &&& own.range.from < own.range.to
    &&& other.range.from < other.range.to
    &&& minute.from < minute.to
    &&& own.range.from < other.range.to && other.range.from < own.range.to
    &&& own.range.from < minute.to && minute.from < own.range.to
    &&& other.range.from < minute.to && minute.from < other.range.to
}

pub open spec fn measured_disjoint_rule(
    claims: Seq<MeasuredBindingClaim<'_>>, sandbox: &str, minute: Range,
) -> bool {
    forall |i: int, j: int| #![trigger claims[i], claims[j]]
        0 <= i < claims.len() && 0 <= j < claims.len()
        ==> !measured_claim_conflict(claims[i], claims[j], sandbox, minute)
}


pub open spec fn binding_row_issue(
    row: BindingObservation<'_>, sandbox: &str, owner: &str,
) -> Option<BindingIssue> {
    if row.claim.id@.len() == 0 {
        Some(BindingIssue::EmptyId)
    } else if row.revision == 0 {
        Some(BindingIssue::Revision)
    } else if row.schema_version != 1 {
        Some(BindingIssue::Schema)
    } else if row.proof_version != 1 {
        Some(BindingIssue::Proof)
    } else if row.valid_until is Some && row.valid_until->0 < row.valid_from {
        Some(BindingIssue::Reversed)
    } else if row.claim.sandbox@ == sandbox@ && row.owner@ != owner@ {
        Some(BindingIssue::Owner)
    } else if row.previous_equal == Some(false) {
        Some(BindingIssue::Duplicate)
    } else {
        None
    }
}

pub open spec fn binding_validation_rule(
    rows: Seq<BindingObservation<'_>>, sandbox: &str, owner: &str, minute: Range,
    result: Result<(), BindingIssue>,
) -> bool {
    let valid = forall |i: int| 0 <= i < rows.len() ==> binding_row_issue(#[trigger] rows[i], sandbox, owner) is None;
    let claims = rows.map_values(|row: BindingObservation<'_>| row.claim);
    let disjoint = measured_disjoint_rule(claims, sandbox, minute);
    &&& valid ==> (if disjoint { result == Ok(()) } else { result == Err(BindingIssue::Overlap) })
    &&& forall |i: int| 0 <= i < rows.len()
        && binding_row_issue(#[trigger] rows[i], sandbox, owner) is Some
        && (forall |j: int| 0 <= j < i ==> binding_row_issue(#[trigger] rows[j], sandbox, owner) is None)
        ==> result == Err(binding_row_issue(rows[i], sandbox, owner)->0)
}

}
