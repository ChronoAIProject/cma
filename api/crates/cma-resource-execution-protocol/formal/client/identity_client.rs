use cma_resource_execution_protocol::{checked::*, ProtocolError, ProtocolResult};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub fn check_opaque_text_contract(input: &str) {
    let ghost text = input@;
    let ghost all_whitespace = forall|i: int| 0 <= i < text.len() ==> text[i].is_whitespace();
    let ghost has_control = exists|i: int| 0 <= i < text.len() && {
        let code = (#[trigger] text[i]) as u32;
        !(0x20 <= code && (code <= 0x7e || 0xa0 <= code))
    };
    let ghost refused = input.spec_bytes().len() >= 129 || all_whitespace || has_control;
    let returned = check_opaque_text(input);
    let ghost expected = if refused {
        returned == Err(ProtocolError::InvalidIdentity)
    } else {
        returned.is_ok() && returned->Ok_0@ == text
    };
    assert(expected); // checks opaque_text_result with identity_client::check_opaque_text_contract in opaque_id_validates_combined_boundaries
}

proof fn opaque_text_contract_examples(input: &str)
    requires
        input@.len() > 0,
        forall|i: int| 0 <= i < input@.len() ==> (#[trigger] input@[i]) == 'A',
{
    let refused = Err(ProtocolError::InvalidIdentity);
    assert(input.spec_bytes().len() == 128 ==> opaque_text_result(input, Ok(input)));
    assert(input.spec_bytes().len() == 129 ==> opaque_text_result(input, refused));
    reveal_strlit("");
    reveal_strlit(" A ");
    reveal_strlit("\u{3000}");
    reveal_strlit("A\u{009f}");
    assert(opaque_text_result("", refused));
    assert(" A "@ =~= seq![' ', 'A', ' ']);
    assert(encode_utf8(seq![' ', 'A', ' ']).len() == 3) by (compute);
    assert(!" A "@[1].is_whitespace());
    assert(opaque_nonblank(" A "@, 3));
    assert(opaque_text_result(" A ", Ok(" A ")));
    assert(opaque_text_result("\u{3000}", refused));
    assert("A\u{009f}"@[1] == '\u{009f}');
    assert(opaque_has_control("A\u{009f}"@, 2));
    assert(opaque_text_result("A\u{009f}", refused));
}

pub fn check_digest_input_contract(input: &str) {
    let ghost bytes = input.spec_bytes();
    let ghost valid = bytes.len() == 64 && forall|i: int| 0 <= i < bytes.len() ==> {
        let byte = #[trigger] bytes[i];
        (b'0' <= byte <= b'9') || (b'a' <= byte <= b'f')
    };
    let returned = check_digest_input(input);
    let ghost expected = if valid {
        returned.is_ok() && returned->Ok_0@ == input@
    } else {
        returned == Err(ProtocolError::InvalidIdentity)
    };
    assert(expected); // checks digest_input_result with identity_client::check_digest_input_contract in digest_contract
}

proof fn digest_input_contract_examples(input: &str)
    requires
        forall|i: int| 0 <= i < input.spec_bytes().len() ==> (#[trigger] input.spec_bytes()[i]) == b'f',
{
    let refused = Err(ProtocolError::InvalidIdentity);
    assert(input.spec_bytes().len() == 63 ==> digest_input_result(input, refused));
    assert(input.spec_bytes().len() == 64 ==> digest_input_result(input, Ok(input)));
    assert(input.spec_bytes().len() == 65 ==> digest_input_result(input, refused));
}

pub fn check_identity_decode_outcome(decoded: Result<ProtocolResult<u64>, Option<ProtocolError>>) {
    let convert = |error: ProtocolError| -> (result: Option<ProtocolError>)
        ensures result == Some(error),
    { Some(error) };
    let ghost expected = match decoded {
        Err(error) => Err(error),
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(Some(error)),
    };
    let actual = finish_identity_decode(decoded, convert);
    assert(actual == expected); // checks identity_decode_outcome with identity_client::check_identity_decode_outcome in identity_deserialization_preserves_outcomes
}

pub fn check_identity_decode_examples() {
    let convert = |error: ProtocolError| -> (result: Option<ProtocolError>)
        ensures result == Some(error),
    { Some(error) };
    let valid = finish_identity_decode(Ok(Ok(9223372036854775807u64)), convert);
    assert(valid == Ok(9223372036854775807u64));
    let bad_value = finish_identity_decode(
        Ok(Err::<u64, ProtocolError>(ProtocolError::InvalidIdentity)), convert,
    );
    assert(bad_value == Err(Some(ProtocolError::InvalidIdentity)));
    let bad_wire = finish_identity_decode::<u64, _, _>(Err(None), convert);
    assert(bad_wire == Err(None));
}

pub fn check_identity_expectation_text(input: &'static str) {
    let expected = IdentityExpectation(input);
    let actual = expected.as_str();
    assert(actual@ == input@); // checks identity_expectation_text with identity_client::check_identity_expectation_text in identity_diagnostics_use_fixed_text
}

proof fn identity_expectation_examples() {
    reveal_strlit("a bounded opaque identifier");
    reveal_strlit("a lowercase SHA-256 digest");
    let opaque = IdentityExpectation("a bounded opaque identifier");
    let digest = IdentityExpectation("a lowercase SHA-256 digest");
    assert(identity_expectation_text(&opaque, "a bounded opaque identifier"));
    assert(identity_expectation_text(&digest, "a lowercase SHA-256 digest"));
    assert(!identity_expectation_text(&opaque, "a lowercase SHA-256 digest"));
    assert(!identity_expectation_text(&digest, "a bounded opaque identifier"));
}

}
