verus! {

pub open spec fn exact_publication_request(request: &Request, parsed: bool, result: bool) -> bool {
    result == (0 < request.key.spec_bytes().len() <= 512
        && request.appended_at.spec_bytes().len() <= 64
        && request.digest.kind is Generic && request.digest.bytes@.len() == 32 && parsed)
}

pub open spec fn publication_identity_frame(
    agent: &str, incarnation: &str, key: &str, frame: IdentityFrame,
) -> bool {
    (frame.parts@[0] matches IdentityPart::ByteLength(size) && size == agent.spec_bytes().len())
        && (frame.parts@[1] matches IdentityPart::Text(value) && value@ == agent@)
        && (frame.parts@[2] matches IdentityPart::Text(value) && value@ == incarnation@)
        && (frame.parts@[3] matches IdentityPart::ByteLength(size) && size == key.spec_bytes().len())
        && (frame.parts@[4] matches IdentityPart::Text(value) && value@ == key@)
        && frame.separator@ == ":"@
}

pub open spec fn publication_receipt_inputs(receipt: &Stored, valid: bool) -> bool {
    valid == (receipt.format == 1
        && 0 < receipt.agent.spec_bytes().len() <= 512
        && receipt.incarnation.spec_bytes().len() == 64
        && 0 < receipt.owner.spec_bytes().len() <= 512
        && receipt.revision >= 0 && 0 <= receipt.sequence <= 9_007_199_254_740_991
        && 0 < receipt.request.key.spec_bytes().len() <= 512
        && receipt.request.appended_at.spec_bytes().len() <= 64)
}

pub open spec fn exact_publication_receipt(
    receipt: &Stored, rendered: &str, appended: bool, admitted: bool, result: bool,
) -> bool {
    let recovery = match receipt.recovery {
        Some(proof) => receipt.kind is CapacityRecovery && proof.name is CapacityRecovery && proof.revision > 0,
        None => !(receipt.kind is CapacityRecovery),
    };
    result == (receipt.id@ == rendered@ && publication_receipt_inputs(receipt, true)
        && exact_publication_request(&receipt.request, appended, true)
        && admitted && receipt.writer.name is Segments && receipt.writer.revision > 0 && recovery)
}

pub open spec fn exact_publication_binding(
    stored: &PublicationBinding, requested: &PublicationBinding,
    retained: Fingerprint, observed: Fingerprint, result: AdmissionRead,
) -> bool {
    crate::agent_log_reader_rules::publication_admission_read(
        stored, requested, retained.kind == observed.kind && retained.bytes@ == observed.bytes@, result,
    )
}

pub open spec fn exact_publication_permit(
    binding: AdmissionRead, retained: AdmissionKind, requested: AdmissionKind,
    captured: (u64, u64), observed: (u64, u64), valid: bool,
) -> bool {
    valid == (binding is Current && retained == requested && captured.0 <= observed.0 <= i64::MAX as u64
        && captured.1 <= observed.1 <= 9_007_199_254_740_991)
}

}
