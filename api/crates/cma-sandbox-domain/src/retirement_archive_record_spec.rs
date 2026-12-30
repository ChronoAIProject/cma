use cma_runtime_wire::canonical_uuid_rule;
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

pub open spec fn retirement_archive_requirement_rule(gate: &RetirementArchiveRequirement, allowed: bool) -> bool {
    let checked_digests = |digests: (Seq<char>, Seq<char>, Seq<char>)|
        digest_text(digests.0) && digest_text(digests.1) && digest_text(digests.2);
    allowed <==> (gate.format == 1
        && canonical_uuid_rule(vstd::utf8::encode_utf8(gate.operation_id@))
        && checked_digests((gate.plan_sha256@, gate.source_sha256@, gate.exclusion_sha256@))
        && (gate.verified is Some ==> checked_digests(retirement_archive_receipt_fields(&gate.verified->0))))
}

pub open spec fn digest_text(value: Seq<char>) -> bool {
    let bytes = vstd::utf8::encode_utf8(value);
    bytes.len() == 64
        && forall|index: int| 0 <= index < bytes.len()
            ==> crate::binding::validation::binding_digest_byte(#[trigger] bytes[index])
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

pub open spec fn retirement_archive_save_rule(
    current: Option<&RetirementArchiveRequirement>,
    next: Option<&RetirementArchiveRequirement>,
    status: SandboxStatus,
    allowed: bool,
) -> bool {
    allowed == (retirement_archive_preservation_rule(current, next, true)
        && (next is Some ==> retirement_archive_requirement_rule(next->0, true)
            && (status is Retiring || status is Retired)))
}

pub open spec fn retirement_archive_state_rule(
    gate: Option<&RetirementArchiveRequirement>, status: SandboxStatus, allowed: bool,
) -> bool {
    allowed == (gate is Some ==>
        retirement_archive_requirement_rule(gate->0, true)
            && retirement_archive_status_rule(status, Some(gate->0.verified is Some), true))
}

} // verus!
