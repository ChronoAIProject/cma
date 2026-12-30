use crate::binding::validation::binding_digest_shape;

verus! {

pub open spec fn retirement_archive_digests_rule(
    plan: &str,
    source: &str,
    exclusions: &str,
    valid: bool,
) -> bool {
    valid <==> (binding_digest_shape(plan, true)
        && binding_digest_shape(source, true) && binding_digest_shape(exclusions, true))
}

pub open spec fn retirement_archive_requirement_rule(
    format: u32,
    operation: &str,
    canonical_operation: Option<&str>,
    inputs: (&str, &str, &str),
    receipt: Option<(&str, &str, &str)>,
    allowed: bool,
) -> bool {
    let recognized_operation = exists |canonical: &str|
        canonical_operation == Some(canonical)
        && canonical@ == operation@
        && operation@ != "00000000-0000-0000-0000-000000000000"@;
    let complete_receipt = forall |digests: (&str, &str, &str)| receipt == Some(digests)
        ==> retirement_archive_digests_rule(digests.0, digests.1, digests.2, true);
    allowed <==> (format == 1 && recognized_operation
        && retirement_archive_digests_rule(inputs.0, inputs.1, inputs.2, true)
        && complete_receipt)
}

pub open spec fn retirement_archive_status_rule(
    status: SandboxStatus,
    verified: Option<bool>,
    allowed: bool,
) -> bool {
    allowed <==> (verified is None || status is Retiring || (status is Retired && verified == Some(true)))
}

} // verus!
