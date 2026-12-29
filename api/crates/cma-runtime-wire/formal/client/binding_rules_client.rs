use cma_runtime_wire::runtime_ledger_maintenance::{binding_rules, LedgerBindingRefusal};

verus! {

spec fn expected_binding_text(text: Seq<char>) -> bool {
    1 <= encode_utf8(text).len() <= 256
        && text.len() > 0
        && !text.first().is_whitespace()
        && !text.last().is_whitespace()
        && !(exists |index: int| 0 <= index < text.len() && {
            let code = (#[trigger] text[index]) as u32;
            code <= 31 || 126 < code < 160
        })
}

spec fn expected_home_id(bytes: Seq<u8>) -> bool {
    bytes.len() == 43 && !(exists |index: int| 0 <= index < bytes.len() && {
        let byte = #[trigger] bytes[index];
        !(b'0' <= byte <= b'9' || b'A' <= byte <= b'Z' || b'a' <= byte <= b'z'
            || byte == b'_' || byte == b'-')
    })
}

spec fn expected_binding_hex(bytes: Seq<u8>, width: nat) -> bool {
    bytes.len() == width && !(exists |index: int| 0 <= index < bytes.len() && {
        let byte = #[trigger] bytes[index];
        byte < b'0' || b'9' < byte < b'a' || b'f' < byte
    })
}

spec fn expected_binding(fields: binding_rules::BindingFields<'_>) -> bool {
    let counters = seq![fields.generation, fields.maintenance_epoch, fields.sandbox_revision];
    let digests = seq![fields.candidate_sha256, fields.exclusion_receipt_sha256,
        fields.recovery_sha256, fields.roots_sha256];
    &&& fields.format@ == "runtime-ledger-binding-v1"@
    &&& expected_binding_text(fields.sandbox_id@)
    &&& expected_binding_text(fields.maintenance_id@)
    &&& expected_home_id(fields.home_identity.spec_bytes())
    &&& expected_uuid(fields.archive_id.spec_bytes())
    &&& expected_binding_hex(fields.boot_id.spec_bytes(), 32)
    &&& !counters.contains(0)
    &&& !(exists |index: int| 0 <= index < 4
        && !expected_binding_hex((#[trigger] digests[index]).spec_bytes(), 64))
}

pub fn check_binding(fields: binding_rules::BindingFields<'_>) {
    let result = binding_rules::validate_binding(fields);
    let ghost expected = if expected_binding(fields) {
        Ok(())
    } else {
        Err(LedgerBindingRefusal::InvalidEvidence)
    };
    assert(result == expected); // checks binding_validation_rule with check_binding in bounded_text::ledger_uuid_keeps_only_the_canonical_non_nil_form
}

pub fn check_binding_comparison(
    left: binding_rules::BindingFields<'_>, right: binding_rules::BindingFields<'_>, equal: bool,
) {
    let same = || -> (result: bool) ensures result { true };
    let different = || -> (result: bool) ensures !result { false };
    assert forall |output: bool| #[trigger] same.ensures((), output) implies output by {};
    assert forall |output: bool| #[trigger] different.ensures((), output) implies !output by {};
    let ghost both_valid = expected_binding(left) && expected_binding(right);
    let result = if equal {
        let observed = binding_rules::validate_binding_for(left, right, same);
        assert(observed == if both_valid { Ok(()) } else { Err(LedgerBindingRefusal::InvalidEvidence) });
        observed
    } else {
        let observed = binding_rules::validate_binding_for(left, right, different);
        assert(observed == if both_valid { Err(LedgerBindingRefusal::BindingChanged) } else { Err(LedgerBindingRefusal::InvalidEvidence) });
        observed
    };
    let ghost expected = match (both_valid, equal) {
        (true, true) => Ok(()),
        (true, false) => Err(LedgerBindingRefusal::BindingChanged),
        _ => Err(LedgerBindingRefusal::InvalidEvidence),
    };
    assert(result == expected); // checks binding_comparison_rule with check_binding_comparison in bounded_text::ledger_invalid_evidence_precedes_binding_change
}

pub fn check_binding_decoder_field(value: &str, field: binding_rules::BindingTextField) {
    use binding_rules::BindingTextField::*;
    let result = binding_rules::check_field(value, field);
    let ghost bytes = value.spec_bytes();
    let ghost allowed = match field {
        Format => value@ == "runtime-ledger-binding-v1"@,
        Identity => expected_binding_text(value@),
        Home => expected_home_id(bytes),
        Boot => expected_binding_hex(bytes, 32),
        Digest => expected_binding_hex(bytes, 64),
        Archive => expected_uuid(bytes),
    };
    let ghost expected = if allowed { Ok(()) } else { Err("invalid ledger binding field") };
    assert(result == expected); // checks binding_field_rule with check_binding_decoder_field in bounded_text::ledger_binding_byte_and_numeric_boundaries
}

pub fn check_binding_decoder_revision(value: u64) {
    let result = binding_rules::check_revision(value);
    let ghost expected = if value > 0 { Ok(value) } else { Err("ledger revision must be positive") };
    assert(result == expected); // checks binding_revision_rule with check_binding_decoder_revision in bounded_text::ledger_binding_byte_and_numeric_boundaries
}

pub fn check_binding_decoder_size(length: usize) {
    let allowed = binding_rules::binding_artifact_size_valid(length);
    assert(!allowed == (length >= 8193)); // checks binding_artifact_size_rule with check_binding_decoder_size in bounded_text::ledger_binding_byte_and_numeric_boundaries
}

}
