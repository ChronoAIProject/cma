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

}
