verus! {
pub open spec fn ledger_binding_rule(binding: &LedgerBindingV1) -> Result<(), LedgerBindingRefusal> {
    use crate::bounded_text::bounded_text_rule;
    use crate::canonical_uuid::canonical_uuid_rule;
    use crate::runtime_status::home_identity_rule;

    let valid = {
        &&& binding.format@ == "runtime-ledger-binding-v1"@
        &&& bounded_text_rule(binding.sandbox_id@, 256, true)
        &&& bounded_text_rule(binding.maintenance_id@, 256, true)
        &&& home_identity_rule(vstd::utf8::encode_utf8(binding.home_identity@))
        &&& ledger_hex::ledger_hex_rule(vstd::utf8::encode_utf8(binding.boot_id@), 32)
        &&& canonical_uuid_rule(vstd::utf8::encode_utf8(binding.archive_id@))
        &&& 0 < binding.generation
        &&& 0 < binding.maintenance_epoch
        &&& 0 < binding.sandbox_revision
        &&& ledger_hex::ledger_hex_rule(vstd::utf8::encode_utf8(binding.roots_sha256@), 64)
        &&& ledger_hex::ledger_hex_rule(vstd::utf8::encode_utf8(binding.candidate_sha256@), 64)
        &&& ledger_hex::ledger_hex_rule(vstd::utf8::encode_utf8(binding.recovery_sha256@), 64)
        &&& ledger_hex::ledger_hex_rule(vstd::utf8::encode_utf8(binding.exclusion_receipt_sha256@), 64)
    };
    if valid { Ok(()) } else { Err(LedgerBindingRefusal::InvalidEvidence) }
}

pub open spec fn ledger_bindings_match(binding: &LedgerBindingV1, other: &LedgerBindingV1) -> bool {
    binding.source_format == other.source_format
        && binding.generation == other.generation
        && binding.maintenance_epoch == other.maintenance_epoch
        && binding.sandbox_revision == other.sandbox_revision
        && binding_text_fields(binding) == binding_text_fields(other)
}

pub open spec fn binding_text_fields(binding: &LedgerBindingV1) -> Seq<Seq<char>> {
    seq![binding.archive_id@, binding.boot_id@, binding.candidate_sha256@,
        binding.exclusion_receipt_sha256@, binding.format@, binding.home_identity@,
        binding.maintenance_id@, binding.recovery_sha256@, binding.roots_sha256@,
        binding.sandbox_id@]
}

pub open spec fn ledger_binding_comparison_rule(
    binding: &LedgerBindingV1, other: &LedgerBindingV1,
) -> Result<(), LedgerBindingRefusal> {
    if ledger_binding_rule(binding).is_err() || ledger_binding_rule(other).is_err() {
        Err(LedgerBindingRefusal::InvalidEvidence)
    } else if ledger_bindings_match(binding, other) {
        Ok(())
    } else {
        Err(LedgerBindingRefusal::BindingChanged)
    }
}
pub closed spec fn artifact_facts(artifact: &LedgerBindingArtifactV1) -> (Seq<u8>, Seq<char>, LedgerBindingV1) {
    (artifact.bytes@, artifact.bytes_sha256@, artifact.binding)
}
pub open spec fn artifact_accepted_rule(parsed: Result<LedgerBindingArtifactV1, LedgerBindingRefusal>, accepted: &LedgerBindingV1, result: Result<LedgerBindingArtifactV1, LedgerBindingRefusal>) -> bool {
    result == match parsed {
        Err(error) => Err(error),
        Ok(artifact) => match ledger_binding_comparison_rule(&artifact_facts(&artifact).2, accepted) {
            Err(error) => Err(error),
            Ok(()) => Ok(artifact),
        },
    }
}
pub open spec fn artifact_size_refusal_rule(length: usize) -> Result<(), LedgerBindingRefusal> {
    if length <= 8192 { Ok(()) } else { Err(LedgerBindingRefusal::Oversized) }
}
pub open spec fn artifact_copy_rule(bytes: Seq<u8>, binding: LedgerBindingV1, hash: Seq<char>, artifact: &LedgerBindingArtifactV1) -> bool {
    artifact_facts(artifact) == (bytes, hash, binding)
}
}
