use cma_resource_execution_protocol::{checked, checked::*, *};
use vstd::prelude::*;

#[path = "identity_client.rs"]
mod identity_client;

include!("sender_client.rs");
include!("original_key_client.rs");

verus! {

pub fn check_opaque_id(id: &OpaqueId) {
    let text = id.as_str();
    assert(text@ == opaque_id_text(id)); // checks opaque_id_as_str_rule with check_opaque_id in getters_preserve_exact_identity_text
}

pub fn check_digest(digest: &Digest) {
    let text = digest.as_str();
    assert(text@ == digest_text(digest)); // checks digest_as_str_rule with check_digest in getters_preserve_exact_identity_text
}

proof fn getter_examples(id: &OpaqueId, digest: &Digest) {
    reveal_strlit(" Instance-É ");
    reveal_strlit("Instance-É");
    reveal_strlit("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
    reveal_strlit("fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210");
    if opaque_id_text(id) == " Instance-É "@ {
        assert(opaque_id_as_str_rule(id, " Instance-É "));
        assert(!opaque_id_as_str_rule(id, "Instance-É"));
    }
    if digest_text(digest) == "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"@ {
        assert(digest_as_str_rule(digest, "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"));
        assert(!digest_as_str_rule(digest, "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"));
    }
}

pub fn check_effect_journal_result<E>(high_water: u64, unresolved_count: u32, mismatch: E) {
    let actual = validate_effect_journal(high_water, unresolved_count, mismatch);
    let ghost accepted = (unresolved_count as int) <= (high_water as int)
        && (high_water as int) < 9_223_372_036_854_775_808;
    let ghost expected = if accepted { Ok(()) } else { Err(mismatch) };
    assert(actual == expected); // checks effect_journal_result_rule with check_effect_journal_result in effect_journal_checks_high_water_and_unresolved_count
}

proof fn effect_journal_boundaries() {
    assert(effect_journal_result_rule(0, 0, 7u8) == Ok(()));
    assert(effect_journal_result_rule(0, 1, 7u8) == Err(7u8));
    assert(effect_journal_result_rule(1, 1, 7u8) == Ok(()));
    assert(effect_journal_result_rule(1, 2, 7u8) == Err(7u8));
    assert(effect_journal_result_rule(4_294_967_294, 4_294_967_295, 7u8) == Err(7u8));
    assert(effect_journal_result_rule(4_294_967_295, 4_294_967_295, 7u8) == Ok(()));
    assert(effect_journal_result_rule(4_294_967_296, 4_294_967_295, 7u8) == Ok(()));
    assert(effect_journal_result_rule(9_223_372_036_854_775_807, 0, 7u8) == Ok(()));
    assert(effect_journal_result_rule(9_223_372_036_854_775_808, 0, 7u8) == Err(7u8));
    assert(effect_journal_result_rule(18_446_744_073_709_551_615, 4_294_967_295, 7u8) == Err(7u8));
}

pub fn check_version_arbitrary(value: u32) {
    let result = version(value);
    assert(result == (if value != 1 { Err(ProtocolError::Unsupported) } else { Ok(()) })); // checks version_result as version with check_version_arbitrary in version_contract
    assert(version_result(1, Ok(())));
    assert(version_result(0, Err(ProtocolError::Unsupported)));
    assert(version_result(2, Err(ProtocolError::Unsupported)));
    assert(!version_result(2, Ok(())));
}

pub fn check_size_arbitrary(length: usize) {
    let result = check_message_size(length);
    assert(result == (if length > 32 * 1024 { Err(ProtocolError::Capacity) } else { Ok(()) })); // checks size_result as size with check_size_arbitrary in decode_contract
    assert(size_result(32768, Ok(())));
    assert(size_result(32769, Err(ProtocolError::Capacity)));
    assert(!size_result(32768, Err(ProtocolError::Capacity)));
}

pub fn check_decoder_arbitrary(length: usize, parsed: Result<u8, bool>) {
    let parser = || -> (result: Result<u8, bool>)
        ensures result == parsed,
    { parsed };
    let actual = decode_bounded(length, parser);
    let expected = if length >= 32 * 1024 + 1 {
        Err(ProtocolError::Capacity)
    } else {
        match parsed {
            Err(_) => Err(ProtocolError::InvalidIdentity),
            Ok(value) => Ok(value),
        }
    };
    assert(actual == expected); // checks bounded_result as bounded with check_decoder_arbitrary in oversized_message_never_calls_the_caller_deserializer
}

pub proof fn check_decoder_boundaries() {
    let accepted = Ok::<u8, bool>(7);
    let rejected = Err::<u8, bool>(true);
    assert(decoded_result(32768, accepted, Ok(7)));
    assert(decoded_result(32768, rejected, Err(ProtocolError::InvalidIdentity)));
    assert(decoded_result(32769, accepted, Err(ProtocolError::Capacity)));
    assert(decoded_result(32769, rejected, Err(ProtocolError::Capacity)));
    assert(!decoded_result(32768, accepted, Err(ProtocolError::Capacity)));
    assert(!decoded_result(32769, accepted, Ok(7)));
}

pub fn check_digest_arbitrary(bytes: &[u8]) {
    let result = check_digest_text(bytes);
    let ghost has_other = exists|i: int| 0 <= i < bytes@.len() &&
        (#[trigger] bytes@[i] < b'0' || (b'9' < bytes@[i] && bytes@[i] < b'a') || bytes@[i] > b'f');
    assert(result == (if bytes@.len() < 64 || bytes@.len() > 64 || has_other { Err(ProtocolError::InvalidIdentity) } else { Ok(()) })); // checks digest_result as digest with check_digest_arbitrary in digest_contract
    let ghost high = Seq::new(64, |i: int| b'f');
    let ghost uppercase = high.update(63, b'A');
    assert(high[0] == b'f');
    assert(uppercase[63] == b'A');
    assert(digest_result(high, Ok(())));
    assert(digest_result(uppercase, Err(ProtocolError::InvalidIdentity)));
    assert(digest_result(Seq::new(63, |i: int| b'f'), Err(ProtocolError::InvalidIdentity)));
    assert(digest_result(Seq::new(65, |i: int| b'f'), Err(ProtocolError::InvalidIdentity)));
}

pub fn check_generation_arbitrary(value: u64) {
    let result = Generation::new(value);
    assert(if value == 0 || value >= 0x8000_0000_0000_0000 { result == Err(ProtocolError::InvalidIdentity) } else { result.is_ok() && number(result->Ok_0) == value }); // checks generation_result as generation with check_generation_arbitrary in generation_contract
    assert(generation_result(0, Err(ProtocolError::InvalidIdentity)));
    assert(!generation_result(1, Err(ProtocolError::InvalidIdentity)));
    assert(!generation_result(9223372036854775807, Err(ProtocolError::InvalidIdentity)));
    assert(generation_result(9223372036854775808, Err(ProtocolError::InvalidIdentity)));
    assert(generation_result(18446744073709551615, Err(ProtocolError::InvalidIdentity)));
}

pub fn check_generation_projection(value: Generation) {
    let result = value.get();
    assert(result == number(value)); // checks generation_value as generation_value with check_generation_projection in generation_contract
    assert(generation_value(value, number(value)));
    assert(number(value) >= 1 && number(value) < 9223372036854775807 ==>
        !generation_value(value, (number(value) + 1) as u64));
}

pub fn check_successor_arbitrary(value: Generation) {
    let result = value.successor();
    let ghost base = number(value) as int;
    let ghost next = base + 1;
    assert(if next <= 9223372036854775807 { result.is_ok() && number(result->Ok_0) == next } else if next > 18446744073709551615 { result == Err(ProtocolError::Capacity) } else { result == Err(ProtocolError::InvalidIdentity) }); // checks next_generation as successor with check_successor_arbitrary in generation_contract
    assert(base == 9223372036854775806 ==> !next_generation(value, Err(ProtocolError::InvalidIdentity)));
    assert(base == 9223372036854775807 ==> next_generation(value, Err(ProtocolError::InvalidIdentity)));
    assert(base == 18446744073709551615 ==> next_generation(value, Err(ProtocolError::Capacity)));
}

pub fn check_revision_arbitrary(share: u64, policy: u64) {
    let result = check_share_revision(share, policy);
    assert(result == (if policy < share { Err(ProtocolError::InvalidIdentity) } else { Ok(()) })); // checks revision_result as revision with check_revision_arbitrary in request_contract
    assert(revision_result(5, 6, Ok(())));
    assert(revision_result(6, 6, Ok(())));
    assert(revision_result(7, 6, Err(ProtocolError::InvalidIdentity)));
}

pub fn check_closing_binding_arbitrary(
    binding: ClosingBinding<u32, i64>, granted_family: Option<i64>, channel: u32,
) {
    let matches_authority = |actual: u32| -> (r: bool)
        ensures r == (actual == channel),
    { actual == channel };
    let matches_family = |revoked: i64, granted: i64| -> (r: bool)
        ensures r == (revoked == granted),
    { revoked == granted };
    let expected = match (granted_family, &binding) {
        (None, ClosingBinding::Share { .. }) => None,
        (Some(grant), ClosingBinding::Share { family, watermark }) => Some((grant == *family, *watermark)),
        (_, ClosingBinding::Channel { authority, watermark }) => Some((channel == *authority, *watermark)),
    };
    let actual = select_closing_binding(binding, granted_family, matches_authority, matches_family);
    assert(actual == expected); // checks closing_binding_result as closing_binding with check_closing_binding_arbitrary in closing_selection_uses_the_bound_family_or_authority
}

pub fn check_closing_binding_edges(watermark: Generation) {
    let channel = |actual: u32| -> (r: bool)
        ensures r == (actual == 11),
    { actual == 11 };
    let family = |revoked: i64, granted: i64| -> (r: bool)
        ensures r == (revoked == granted),
    { revoked == granted };
    let share_close: ClosingBinding<u32, i64> = ClosingBinding::Share { family: 12, watermark };
    assert(closing_binding_result(share_close, None, channel, family, None));
    assert(!closing_binding_result(share_close, None, channel, family, Some((true, watermark))));
}

pub fn check_closing_arbitrary(closing: Option<(bool, Generation)>) {
    let result = choose_watermark(closing);
    assert(result == (match closing { None | Some((false, _)) => Err(ProtocolError::EvidenceMismatch), Some((true, watermark)) => Ok(watermark) })); // checks closing_result as closing with check_closing_arbitrary in request_contract
    assert(closing_result(None, Err(ProtocolError::EvidenceMismatch)));
    assert(forall|watermark: Generation| closing_result(Some((true, watermark)), Ok(watermark)));
    assert(forall|watermark: Generation| closing_result(Some((false, watermark)), Err(ProtocolError::EvidenceMismatch)));
}

pub fn check_sender_arbitrary(equal: bool) {
    let result = check_sender(equal);
    assert(result == (if !equal { Err(ProtocolError::AudienceMismatch) } else { Ok(()) })); // checks sender_result as sender with check_sender_arbitrary in request_contract
    assert(sender_result(true, Ok(())));
    assert(sender_result(false, Err(ProtocolError::AudienceMismatch)));
    assert(!sender_result(false, Err(ProtocolError::EvidenceMismatch)));
}

pub fn check_evidence_arbitrary(equal: bool) {
    let result = check_evidence(equal);
    assert(result == (if !equal { Err(ProtocolError::EvidenceMismatch) } else { Ok(()) })); // checks evidence_result as evidence with check_evidence_arbitrary in request_contract
    assert(evidence_result(true, Ok(())));
    assert(evidence_result(false, Err(ProtocolError::EvidenceMismatch)));
    assert(!evidence_result(false, Ok(())));
}

pub fn check_fence_arbitrary(durable: u64, need: u64, recorded: u64, barrier: u64, stop: u64, closed: bool) {
    let result = check_receipt_fence(durable, need, recorded, barrier, stop, closed);
    assert(result == (if need != durable || recorded != barrier || stop <= barrier || !closed { Err(ProtocolError::EvidenceMismatch) } else { Ok(()) })); // checks fence_result as fence with check_fence_arbitrary in receipt_contract
    assert(fence_result(7, 7, 21, 21, 22, true, Ok(())));
    assert(fence_result(7, 7, 21, 21, 21, true, Err(ProtocolError::EvidenceMismatch)));
    assert(fence_result(7, 7, 21, 21, 22, false, Err(ProtocolError::EvidenceMismatch)));
    assert(fence_result(7, 8, 21, 21, 22, true, Err(ProtocolError::EvidenceMismatch)));
    assert(fence_result(7, 7, 20, 21, 22, true, Err(ProtocolError::EvidenceMismatch)));
}

pub fn check_request_evidence_arbitrary(
    sender_matches: bool, retained_matches: bool, closing_result: ProtocolResult<Generation>,
) {
    let retained = || -> (result: bool)
        ensures result == retained_matches,
    { retained_matches };
    let closing = || -> (result: ProtocolResult<Generation>)
        ensures result == closing_result,
    { closing_result };
    let actual = check_request_evidence(sender_matches, retained, closing);
    let expected = match (sender_matches, retained_matches) {
        (true, true) => closing_result,
        (true, false) => Err(ProtocolError::EvidenceMismatch),
        (false, _) => Err(ProtocolError::AudienceMismatch),
    };
    assert(actual == expected); // checks request_evidence_result as request_evidence with check_request_evidence_arbitrary in request_refusal_order_preserves_closing_result
}

pub proof fn check_request_evidence_edges() {
    assert(request_refusal(false, false) == Some(ProtocolError::AudienceMismatch));
    assert(request_refusal(false, true) == Some(ProtocolError::AudienceMismatch));
    assert(request_refusal(true, false) == Some(ProtocolError::EvidenceMismatch));
    assert(request_refusal(true, true) == None);
}

pub fn check_id_size_arbitrary(blank: bool, length: usize) {
    let result = check_id_shape(blank, length);
    assert(result == (if blank || length >= 129 { Err(ProtocolError::InvalidIdentity) } else { Ok(()) })); // checks id_shape_result as identity_size with check_id_size_arbitrary in opaque_id_validates_combined_boundaries
    assert(id_shape_result(false, 128, Ok(())));
    assert(id_shape_result(false, 129, Err(ProtocolError::InvalidIdentity)));
    assert(id_shape_result(true, 1, Err(ProtocolError::InvalidIdentity)));
}

pub fn check_id_control_arbitrary(control: bool) {
    let result = check_id_control(control);
    assert(result == (if !control { Ok(()) } else { Err(ProtocolError::InvalidIdentity) })); // checks id_control_result as identity_control with check_id_control_arbitrary in opaque_id_validates_combined_boundaries
    assert(id_control_result(false, Ok(())));
    assert(id_control_result(true, Err(ProtocolError::InvalidIdentity)));
    assert(!id_control_result(true, Ok(())));
}

pub fn check_opaque_id_arbitrary(blank: bool, byte_len: usize, has_control: bool) {
    let scan = || -> (result: bool)
        ensures result == has_control,
    { has_control };
    let actual = checked::check_opaque_id(blank, byte_len, scan);
    let expected = if !blank && !has_control && byte_len < 129 {
        Ok(())
    } else {
        Err(ProtocolError::InvalidIdentity)
    };
    assert(actual == expected); // checks opaque_id_result as opaque_id with check_opaque_id_arbitrary in opaque_id_validates_combined_boundaries
}

pub proof fn check_opaque_id_edges() {
    assert(opaque_id_outcome(false, 128, false, Ok(())));
    assert(!opaque_id_outcome(false, 128, false, Err(ProtocolError::InvalidIdentity)));
    assert(opaque_id_outcome(false, 129, false, Err(ProtocolError::InvalidIdentity)));
    assert(!opaque_id_outcome(false, 129, false, Ok(())));
    assert(opaque_id_outcome(false, 128, true, Err(ProtocolError::InvalidIdentity)));
    assert(opaque_id_outcome(true, 128, false, Err(ProtocolError::InvalidIdentity)));
}

pub fn check_generation_decode_arbitrary(decoded: Result<u64, u32>) {
    let result = check_decoded_generation(decoded);
    let ghost matches_expected = match decoded {
        Err(error) => result == Err(error),
        Ok(raw) if raw == 0 || raw >= 0x8000_0000_0000_0000 => {
            result == Ok(Err(ProtocolError::InvalidIdentity))
        }
        Ok(raw) => result.is_ok() && result->Ok_0.is_ok() && number(result->Ok_0->Ok_0) == raw,
    };
    assert(matches_expected); // checks generation_decode_result as generation_decode with check_generation_decode_arbitrary in generation_deserialization_preserves_outcomes
}

pub proof fn check_generation_decode_edges() {
    let invalid = Ok::<ProtocolResult<Generation>, u32>(Err(ProtocolError::InvalidIdentity));
    assert(generation_decode_result(Err(71u32), Err(71u32)));
    assert(!generation_decode_result(Err(71u32), Err(72u32)));
    assert(!generation_decode_result(Err(71), invalid));
    assert(generation_decode_result(Ok(0), invalid));
    assert(!generation_decode_result(Ok(1), invalid));
    assert(!generation_decode_result(Ok(9223372036854775807), invalid));
    assert(generation_decode_result(Ok(9223372036854775808), invalid));
    assert(generation_decode_result(Ok(18446744073709551615), invalid));
    assert(forall|generation: Generation|
        generation_decode_result(Ok::<u64, u32>(1), Ok(Ok(generation))) <==> number(generation) == 1);
    assert(forall|generation: Generation|
        generation_decode_result(Ok::<u64, u32>(9223372036854775807), Ok(Ok(generation)))
            <==> number(generation) == 9223372036854775807);
    assert(!generation_decode_result(Ok(0), Err::<ProtocolResult<Generation>, u32>(71)));
}

pub fn check_identity_diagnostics(diagnostic: Diagnostic) {
    let ghost expected = match diagnostic {
        Diagnostic::DigestExpected => "a lowercase SHA-256 digest",
        Diagnostic::OpaqueIdExpected => "a bounded opaque identifier",
        Diagnostic::DigestDebug => "Digest([redacted])",
        Diagnostic::OpaqueIdDebug => "OpaqueId([redacted])",
    };
    let text = diagnostic_text(diagnostic);
    assert(text@ == expected@); // checks diagnostic_text_rule as identity_diagnostics with check_identity_diagnostics in identity_deserialization_preserves_outcomes
}

proof fn identity_diagnostic_examples() {
    reveal_strlit("OpaqueId([redacted])");
    reveal_strlit("a bounded opaque identifier");
    reveal_strlit("Digest([redacted])");
    reveal_strlit("a lowercase SHA-256 digest");
    reveal_strlit("");
    reveal_strlit("an opaque identifier");
    reveal_strlit("a SHA-256 digest");

    assert(diagnostic_text_rule(Diagnostic::OpaqueIdDebug, "OpaqueId([redacted])"));
    assert(!diagnostic_text_rule(Diagnostic::OpaqueIdDebug, ""));
    assert(diagnostic_text_rule(Diagnostic::OpaqueIdExpected, "a bounded opaque identifier"));
    assert(!diagnostic_text_rule(Diagnostic::OpaqueIdExpected, "an opaque identifier"));
    assert(diagnostic_text_rule(Diagnostic::DigestDebug, "Digest([redacted])"));
    assert(!diagnostic_text_rule(Diagnostic::DigestDebug, ""));
    assert(diagnostic_text_rule(Diagnostic::DigestExpected, "a lowercase SHA-256 digest"));
    assert(!diagnostic_text_rule(Diagnostic::DigestExpected, "a SHA-256 digest"));
}

pub fn check_digest_retains_suffix(digest: &Digest)
    requires digest_text(digest) == "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"@,
{
    let borrowed = digest.as_str();
    proof {
        reveal_strlit("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
        reveal_strlit("0edcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210");
    }
    let ghost same_initial = "0edcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    assert(borrowed@.len() == same_initial@.len());
    assert(borrowed@[0] == same_initial@[0]);
    assert(borrowed@[1] != same_initial@[1]);
}

}
