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
    let recognized_operation = match canonical_operation {
        None => false,
        Some(canonical) => canonical@ == operation@
            && operation@ != "00000000-0000-0000-0000-000000000000"@,
    };
    let complete_receipt = match receipt {
        None => true,
        Some(digests) => retirement_archive_digests_rule(digests.0, digests.1, digests.2, true),
    };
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

pub open spec fn retirement_archive_receipt_fields(
    receipt: &RetirementArchiveReceipt,
) -> (Seq<char>, Seq<char>, Seq<char>) {
    (receipt.manifest_sha256@, receipt.custody_sha256@, receipt.verification_sha256@)
}

pub open spec fn retirement_archive_requirement_fields(
    gate: &RetirementArchiveRequirement,
) -> (u32, Seq<char>, Seq<char>, Seq<char>, Seq<char>) {
    (gate.format, gate.operation_id@, gate.plan_sha256@, gate.source_sha256@, gate.exclusion_sha256@)
}

pub open spec fn retirement_archive_preservation_rule(
    current: Option<&RetirementArchiveRequirement>,
    next: Option<&RetirementArchiveRequirement>,
    allowed: bool,
) -> bool {
    allowed <==> (current is None && next is None)
        || (current is Some && next is Some
            && current->0.verified is Some && next->0.verified is Some
            && retirement_archive_requirement_fields(current->0) == retirement_archive_requirement_fields(next->0)
            && retirement_archive_receipt_fields(&current->0.verified->0)
                == retirement_archive_receipt_fields(&next->0.verified->0))
}

} // verus!
