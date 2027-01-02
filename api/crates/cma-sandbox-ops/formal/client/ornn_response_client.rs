use cma_sandbox_ops::agent_skills::response_rules::{
    ornn_envelope, ornn_material_authority, ornn_response_release, ornn_reply_fields, OrnnReplyFieldsError, OrnnEnvelopeError, OrnnMaterialError,
};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_ornn_envelope_rule(body: u64) {
    let declared = ornn_envelope(true, Some(body));
    let empty_with_error = ornn_envelope::<u64>(true, None);
    let empty_without_error = ornn_envelope::<u64>(false, None);
    let present = ornn_envelope(false, Some(body));
    assert(declared == Err(OrnnEnvelopeError::ErrorPresent) && empty_with_error == Err(OrnnEnvelopeError::ErrorPresent) && empty_without_error == Err(OrnnEnvelopeError::DataMissing) && present == Ok(body)); // checks ornn_envelope_rule with ornn_response_client::check_ornn_envelope_rule in agent_skill_response::reports_the_envelope_error_before_missing_or_supplied_material
}

pub fn check_ornn_material_authority_rule(expected: &str, foreign: &str)
    requires expected@ != foreign@,
{
    let missing = ornn_material_authority(true, None, expected, foreign);
    let private = ornn_material_authority(true, Some(true), expected, expected);
    let foreign_public = ornn_material_authority(true, Some(false), expected, foreign);
    let matching_public = ornn_material_authority(true, Some(false), expected, expected);
    let matching_private = ornn_material_authority(false, Some(true), expected, expected);
    assert(missing == Err(OrnnMaterialError::PublicVisibilityRequired));
    assert(private == Err(OrnnMaterialError::PublicVisibilityRequired)); // checks ornn_material_authority_rule with ornn_response_client::check_ornn_material_authority_rule in agent_skill_response::shared_material_requires_the_exact_explicitly_public_skill
    assert(foreign_public == Err(OrnnMaterialError::IdentityChanged));
    assert(matching_public is Ok);
    assert(matching_private is Ok);
}


pub fn check_ornn_response_release_rule(requested: &str, observed: &str) {
    proof {
        reveal_strlit("1.2");
        assert("1.2"@ =~= seq!['1', '.', '2']);
        is_ascii_spec_bytes("1.2");
        assert("1.2".spec_bytes() =~= seq![b'1', b'.', b'2']);
        reveal_strlit("2.1");
        assert("2.1"@ =~= seq!['2', '.', '1']);
        is_ascii_spec_bytes("2.1");
        assert("2.1".spec_bytes() =~= seq![b'2', b'.', b'1']);
        reveal_strlit("@stable");
        assert("@stable"@ =~= seq!['@', 's', 't', 'a', 'b', 'l', 'e']);
        is_ascii_spec_bytes("@stable");
        assert("@stable".spec_bytes() =~= seq![b'@', b's', b't', b'a', b'b', b'l', b'e']);
        reveal_strlit("01.2");
        assert("01.2"@ =~= seq!['0', '1', '.', '2']);
        is_ascii_spec_bytes("01.2");
        assert("01.2".spec_bytes() =~= seq![b'0', b'1', b'.', b'2']);
    }
    let literal = Some("1.2");
    let pinned = ornn_response_release(literal, "1.2");
    assert(pinned);
    let floating = ornn_response_release(Some("@stable"), "2.1");
    assert(floating);
    let wrong_pin = ornn_response_release(literal, "2.1");
    assert(!wrong_pin); // checks ornn_response_release_rule with ornn_response_client::check_ornn_response_release_rule in agent_skill_response::only_a_literal_release_pins_the_provider_version
    let malformed = ornn_response_release(None, "01.2");
    assert(!malformed);
    let candidate = ornn_response_release(Some(requested), observed);
    assert(candidate ==> 3 <= observed.spec_bytes().len() <= 20);
}

pub fn check_ornn_reply_fields_rule() {
    proof {
        reveal_strlit("1.2");
        assert("1.2"@ =~= seq!['1', '.', '2']);
        is_ascii_spec_bytes("1.2");
        assert("1.2".spec_bytes() =~= seq![b'1', b'.', b'2']);
        reveal_strlit("a");
        assert("a"@ =~= seq!['a']);
        is_ascii_spec_bytes("a");
        assert("a".spec_bytes() =~= seq![b'a']);
        reveal_strlit(" a");
        assert(" a"@ =~= seq![' ', 'a']);
        is_ascii_spec_bytes(" a");
        assert(" a".spec_bytes() =~= seq![b' ', b'a']);
        reveal_strlit("");
        is_ascii_spec_bytes("");
        assert("".spec_bytes().len() == 0);
    }
    let bad_name = ornn_reply_fields(None, "1.2", " a", "");
    let bad_digest = ornn_reply_fields(None, "1.2", "a", "");
    let bad_version = ornn_reply_fields(None, "", " a", "");
    assert(bad_name == Err(OrnnReplyFieldsError::Name) && bad_digest == Err(OrnnReplyFieldsError::Digest) && bad_version == Err(OrnnReplyFieldsError::Release)); // checks ornn_reply_fields_rule with ornn_response_client::check_ornn_reply_fields_rule in agent_skill_response::provider_material_reports_the_original_first_refusal
}

}
