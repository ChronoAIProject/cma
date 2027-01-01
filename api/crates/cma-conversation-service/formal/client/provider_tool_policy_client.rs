use cma_conversation_service::provider_tool_policy::{
    provider_tool_body, provider_tool_capability, provider_tool_credential_bytes,
    provider_tool_decoded_credential, provider_tool_json_media,
    provider_decoded_fields_reflect, provider_header_reflects, provider_response_headers_reflect,
    provider_tool_credential_bytes_rule, provider_tool_decoded_credential_rule,
    provider_tool_response_chunk, provider_tool_response_head, provider_tool_response_json, provider_tool_setup,
    provider_tool_single_header, provider_tool_target, ProviderToolBodyRefusal,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_provider_tool_target(query: bool, scheme: bool, authority: bool, encoding: bool) {
    let admitted = provider_tool_target(query, scheme, authority, encoding);
    assert(admitted ==> !authority); // checks provider_tool_target_rule with check_provider_tool_target in provider_tool_relay_admits_only_the_original_requests
    assert(admitted ==> !query && !scheme && !encoding);
    let relative = provider_tool_target(false, false, false, false);
    let absolute_authority = provider_tool_target(false, false, true, false);
    assert(relative);
    assert(!absolute_authority);
}

pub fn check_provider_tool_setup() {
    let unsupported = provider_tool_setup("1.0", "tools/call");
    assert(unsupported.is_none()); // checks provider_tool_setup_rule with check_provider_tool_setup in provider_tool_relay_admits_only_the_original_requests
    let initialize = provider_tool_setup("2.0", "initialize");
    let ping = provider_tool_setup("2.0", "ping");
    let list = provider_tool_setup("2.0", "tools/list");
    let notification = provider_tool_setup("2.0", "notifications/initialized");
    let call = provider_tool_setup("2.0", "tools/call");
    let unknown = provider_tool_setup("2.0", "tools/unknown");
    assert(initialize == Some(true));
    assert(ping == Some(true));
    assert(list == Some(true));
    assert(notification == Some(true));
    assert(call == Some(false));
    assert(unknown.is_none());
}

pub fn check_provider_tool_capability(value: &str) {
    let result = provider_tool_capability(value);
    assert(match result { Some(capability) => capability.spec_bytes() == value.spec_bytes().skip(7), None => true }); // checks provider_tool_capability_rule with check_provider_tool_capability in provider_tool_capability_borrows_the_exact_utf8_suffix
    proof {
        reveal_strlit("Bearer ");
        reveal_strlit("bearer ");
        assert(vstd::utf8::encode_utf8("Bearer "@).len() == 7) by (compute);
        assert(vstd::utf8::encode_utf8("bearer "@).len() == 7) by (compute);
    }
    let missing = provider_tool_capability("Bearer ");
    assert(missing.is_none());
    let wrong_scheme = provider_tool_capability("bearer ");
    assert(wrong_scheme.is_none());
}

pub fn check_provider_tool_response_head(status: u16) {
    let gzip = [b'g', b'z', b'i', b'p'];
    let identity = [b'i', b'd', b'e', b'n', b't', b'i', b't', b'y'];
    let encoded = provider_tool_response_head(status, Some(&gzip));
    assert(!encoded); // checks provider_tool_response_head_rule with check_provider_tool_response_head in provider_tool_response_keeps_the_original_head_and_size_limits
    let redirect = provider_tool_response_head(300, None);
    let final_redirect = provider_tool_response_head(399, Some(&identity));
    let unencoded = provider_tool_response_head(299, None);
    let explicit_identity = provider_tool_response_head(400, Some(&identity));
    assert(!redirect && !final_redirect);
    assert(unencoded && explicit_identity);
}

pub fn check_provider_tool_response_chunk(received: usize, chunk: usize) {
    let full = provider_tool_response_chunk(4_194_303, 1);
    assert(full); // checks provider_tool_response_chunk_rule with check_provider_tool_response_chunk in provider_tool_response_keeps_the_original_head_and_size_limits
    let overflow = provider_tool_response_chunk(4_194_304, 1);
    assert(!overflow);
    let included = provider_tool_response_chunk(received, chunk);
    assert(included && chunk > 0 ==> received as int + chunk as int <= 4_194_304);
}

pub fn check_provider_tool_credential_bytes() {
    let original = [b'x', b'z', b'k'];
    let matched = [b'z', b'k'];
    let absent = [b'k', b'z'];
    let empty: [u8; 0] = [];
    let last_window = provider_tool_credential_bytes(&original, &matched);
    proof {
        assert(matched@.len() == 2);
        assert(original@.len() == 3);
        assert(exists |i: int| 0 <= i && i + matched@.len() <= original@.len()
            && #[trigger] original@.subrange(i, i + matched@.len() as int) == matched@) by {
            assert(original@.subrange(1, 1 + matched@.len() as int) =~= matched@);
        }
    }
    assert(last_window); // checks provider_tool_credential_bytes_rule with check_provider_tool_credential_bytes in provider_tool_credential_checks_every_nonempty_byte_window
    let unmatched = provider_tool_credential_bytes(&original, &absent);
    assert(!unmatched);
    let no_value = provider_tool_credential_bytes(&original, &empty);
    assert(!no_value);
}

pub fn check_provider_tool_json_media(token: &[u8]) {
    let allowed = provider_tool_json_media(token);
    assert(allowed ==> token@.len() == 16); // checks provider_tool_json_media_rule with check_provider_tool_json_media in provider_tool_media_type_uses_exact_ascii_case_folding
    let wrong_token = [b'j', b's', b'o', b'n'];
    let wrong = provider_tool_json_media(&wrong_token);
    assert(!wrong);
}

pub fn check_provider_tool_single_header(first: u32) {
    let single = provider_tool_single_header(Some(first), None::<u8>);
    assert(single == Ok(Some(first))); // checks provider_tool_single_header_rule with check_provider_tool_single_header in provider_tool_headers_refuse_duplicates_and_preserve_the_first
    let missing = provider_tool_single_header(None::<u32>, None::<u8>);
    assert(missing == Ok(None));
    let repeated = provider_tool_single_header(Some(first), Some(1u8));
    assert(repeated is Err);
}

pub fn check_provider_tool_body(body: u32) {
    let completed = provider_tool_body::<u32, u16, u8>(Ok(Ok(body)));
    assert(completed == Ok(body)); // checks provider_tool_body_rule with check_provider_tool_body in provider_tool_body_preserves_success_and_exact_refusal
    let timed_out = provider_tool_body(Err::<Result<u32, u16>, u8>(5));
    assert(timed_out == Err(ProviderToolBodyRefusal::TimedOut));
    let rejected = provider_tool_body::<u32, u16, u8>(Ok(Err(13)));
    assert(rejected == Err(ProviderToolBodyRefusal::TooLarge));
}

pub fn check_provider_tool_decoded_credential(text: &[u8], credential: &[u8]) {
    let empty = [];
    let empty_matches = provider_tool_decoded_credential(text, &empty);
    assert(empty_matches); // checks provider_tool_decoded_credential_rule with check_provider_tool_decoded_credential in provider_tool_decoded_text_keeps_empty_and_exact_substrings
    let found = provider_tool_decoded_credential(text, credential);
    assert(found ==> credential@.len() <= text@.len());
    let decoded = [b'a', b'b', b'c'];
    let suffix = [b'b', b'c'];
    let wrong = [b'x'];
    let suffix_matches = provider_tool_decoded_credential(&decoded, &suffix);
    proof {
        assert(suffix@.len() == 2);
        assert(decoded@.len() == 3);
        assert(exists |i: int| 0 <= i && i + suffix@.len() <= decoded@.len()
            && #[trigger] decoded@.subrange(i, i + suffix@.len() as int) == suffix@) by {
            assert(decoded@.subrange(1, 1 + suffix@.len() as int) =~= suffix@);
        }
    }
    assert(suffix_matches);
    let wrong_matches = provider_tool_decoded_credential(&decoded, &wrong);
    assert(!wrong_matches);
}

pub fn check_provider_tool_response_json(bytes: &[u8]) {
    let received = provider_tool_response_json(bytes);
    assert(received matches Some(body) ==> body@ == bytes@); // checks provider_tool_response_json_rule with check_provider_tool_response_json in provider_tool_response_decodes_every_nonempty_body
    assert(received is None <==> bytes@.len() == 0);
    let empty = [];
    let invalid_json = [b'!'];
    let no_body = provider_tool_response_json(&empty);
    let to_decode = provider_tool_response_json(&invalid_json);
    assert(no_body is None);
    assert(to_decode matches Some(body) && body@ == seq![b'!']);
}



pub fn every_response_header_name_and_value_is_examined() {
    let safe: &[u8] = &[b'a', b'b'];
    let reflected: &[u8] = &[b'x', b'm', b'y'];
    let marker: &[u8] = &[b'm'];
    let tail_name: &[(&[u8], &[u8])] = &[(safe, safe), (reflected, safe)];
    let tail_value: &[(&[u8], &[u8])] = &[(safe, safe), (safe, reflected)];
    let first_value: &[(&[u8], &[u8])] = &[(safe, reflected), (safe, safe)];
    let clean: &[(&[u8], &[u8])] = &[(safe, safe), (safe, safe)];
    let name = provider_response_headers_reflect(tail_name, marker);
    let value = provider_response_headers_reflect(tail_value, marker);
    let first = provider_response_headers_reflect(first_value, marker);
    let absent = provider_response_headers_reflect(clean, marker);
    let empty_credential = provider_response_headers_reflect(tail_name, &[]);
    let empty_headers = provider_response_headers_reflect(&[], marker);
    proof {
        assert(marker@.len() == 1);
        assert(reflected@.len() == 3);
        assert(exists |i: int| 0 <= i && i + marker@.len() <= reflected@.len()
            && #[trigger] reflected@.subrange(i, i + marker@.len() as int) == marker@) by {
            assert(reflected@.subrange(1, 1 + marker@.len() as int) =~= marker@);
        }
        assert(provider_tool_credential_bytes_rule(reflected@, marker@, true));
        assert(tail_name@[1] == (reflected, safe));
        assert(tail_value@[1] == (safe, reflected));
        assert(first_value@[0] == (safe, reflected));
        assert(provider_header_reflects(tail_name@[1], marker@));
        assert(provider_header_reflects(tail_value@[1], marker@));
        assert(provider_header_reflects(first_value@[0], marker@));
        assert forall |i: int| 0 <= i && i + marker@.len() <= safe@.len()
            implies #[trigger] safe@.subrange(i, i + marker@.len() as int) != marker@ by {
            assert(i == 0 || i == 1);
            assert(safe@.subrange(i, i + 1)[0] == safe@[i]);
            assert(safe@[i] != marker@[0]);
        };
        assert(provider_tool_credential_bytes_rule(safe@, marker@, false));
        assert forall |i: int| 0 <= i < clean@.len()
            implies !provider_header_reflects(#[trigger] clean@[i], marker@) by {
            assert(i == 0 || i == 1);
            assert(clean@[i] == (safe, safe));
        };
    }
    assert(name && value && first && !absent && !empty_credential && !empty_headers); // checks provider_response_headers_reflect_rule with provider_tool_policy_client::every_response_header_name_and_value_is_examined in provider_tool_headers::every_response_header_name_and_value_is_examined
}



pub fn every_decoded_response_text_is_examined() {
    let clean: &[u8] = &[b'a', b'b'];
    let reflected: &[u8] = &[b'x', b'm', b'y'];
    let marker: &[u8] = &[b'm'];
    let tail: &[&[u8]] = &[clean, reflected];
    let head: &[&[u8]] = &[reflected, clean];
    let exact = provider_decoded_fields_reflect(tail, marker);
    let reversed = provider_decoded_fields_reflect(head, marker);
    let none = provider_decoded_fields_reflect(&[], &[]);
    let empty_text = provider_decoded_fields_reflect(&[&[]], &[]);
    proof {
        assert(marker@.len() == 1);
        assert(reflected@.len() == 3);
        assert(exists |i: int| 0 <= i && i + marker@.len() <= reflected@.len()
            && #[trigger] reflected@.subrange(i, i + marker@.len() as int) == marker@) by {
            assert(reflected@.subrange(1, 1 + marker@.len() as int) =~= marker@);
        }
        assert(provider_tool_decoded_credential_rule(reflected@, marker@, true));
        assert(tail@[1] == reflected);
        assert(head@[0] == reflected);
    }
    assert(exact && reversed && !none && empty_text); // checks provider_decoded_fields_reflect_rule with provider_tool_policy_client::every_decoded_response_text_is_examined in provider_tool_decoded_fields_keep_empty_and_matching_text_distinct
}

}
