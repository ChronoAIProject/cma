use cma_auth::{custody_rules::*, fencing::observe_subject_fencing};
use cma_types::StoreError;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_bearer_fields_projection(issuer: &str, subject: &str, credential: &[u8], token: &[u8], expiry: Option<(u64, u32)>) {
    let actual = observe_bearer_fields(issuer, subject, credential, token, expiry);
    let exact = observe_bearer_fields("issuer", "é", &[1u8], &[2u8], Some((17, 0)));
    let blank = observe_bearer_fields(" ", "", &[], &[], None);
    proof {
        reveal_strlit("issuer");
        reveal_strlit("é");
        reveal_strlit(" ");
        reveal_strlit("");
        assert("issuer"@[0] == 'i' && !'i'.is_whitespace());
        assert("é"@[0] == 'é' && !'é'.is_whitespace());
        assert(" "@.len() == 1 && " "@[0] == ' ' && ' '.is_whitespace());
    }
    assert(actual.issuer_len == issuer.spec_bytes().len() && actual.subject_len == subject.spec_bytes().len() && actual.credential@ == credential@ && actual.token@ == token@ && actual.expiry == expiry && exact.issuer_has_text && exact.subject_has_text && !blank.issuer_has_text && !blank.subject_has_text); // checks bearer_field_projection_rule with bearer_projection_client::check_bearer_fields_projection in bearer_projection::bearer_projection_preserves_text_bytes_and_times
}

pub fn check_bearer_clock(observed: Option<Result<(u64, u32), u64>>) {
    let actual = observe_bearer_clock(observed);
    let absent = observe_bearer_clock::<u64>(None);
    let expiry = observe_bearer_clock::<u64>(Some(Ok((17, 3))));
    let prior = observe_bearer_clock(Some(Err(7u64)));
    assert((actual matches Ok(Some(expiry)) ==> observed == Some(Ok(expiry))) && absent == Ok(None) && expiry == Ok(Some((17, 3))) && (prior matches Err(StoreError::Malformed(message)) && message@ == "API bearer custody identity is invalid"@)); // checks bearer_clock_observation_rule with bearer_projection_client::check_bearer_clock in bearer_projection::bearer_clock_preserves_absence_and_rejects_pre_epoch
}

pub fn check_subject_fencing_projection(incarnation: &str, revision: u64, generation: u64) {
    let actual = observe_subject_fencing(incarnation, revision, generation, None, false);
    let live = observe_subject_fencing("id", 11, 7, Some(("holder", Some((0, 1)))), true);
    let epoch = observe_subject_fencing("id", 11, 7, Some(("holder", Some((0, 0)))), true);
    let prior = observe_subject_fencing("id", 11, 7, Some(("holder", None)), false);
    let blank = observe_subject_fencing(" ", 11, 7, Some(("", Some((1, 0)))), false);
    proof {
        reveal_strlit("id");
        reveal_strlit("holder");
        reveal_strlit(" ");
        reveal_strlit("");
        assert("id"@[0] == 'i' && !'i'.is_whitespace());
        assert("holder"@[0] == 'h' && !'h'.is_whitespace());
        assert(" "@.len() == 1 && " "@[0] == ' ' && ' '.is_whitespace());
    }
    assert(actual.revision == revision && actual.token_generation == generation && actual.refresh_lease is None && live.incarnation_has_text && live.revision == 11 && live.token_generation == 7 && (live.refresh_lease matches Some(lease) && lease.holder_has_text && lease.after_epoch && lease.has_tokens) && (epoch.refresh_lease matches Some(lease) && !lease.after_epoch) && (prior.refresh_lease matches Some(lease) && !lease.after_epoch && !lease.has_tokens) && !blank.incarnation_has_text && (blank.refresh_lease matches Some(lease) && !lease.holder_has_text && lease.after_epoch && !lease.has_tokens)); // checks subject_fencing_projection_rule with bearer_projection_client::check_subject_fencing_projection in bearer_projection::subject_fencing_keeps_counters_lease_and_epoch_boundary
}

pub fn check_proxy_grant_fields(issuer: &str, service: &str, assertion: &str, subject: &str, incarnation: &str) {
    let actual = proxy_grant_fields_allow_digest(issuer, service, assertion, subject, incarnation);
    let text = "x";
    let blank = "";
    proof {
        assert("x".spec_bytes().len() == 1) by (compute);
        assert("".spec_bytes().len() == 0) by (compute);
        assert(text.spec_bytes().len() == 1);
        assert(blank.spec_bytes().len() == 0);
    }
    let valid = proxy_grant_fields_allow_digest(text, text, text, text, text);
    let missing = proxy_grant_fields_allow_digest(text, text, text, blank, text);
    assert((actual <==> 1 <= issuer.spec_bytes().len() <= 2048 && 1 <= service.spec_bytes().len() <= 256 && 1 <= assertion.spec_bytes().len() <= 256 && 1 <= subject.spec_bytes().len() <= 256 && 1 <= incarnation.spec_bytes().len() <= 256) && valid && !missing); // checks proxy_grant_fields_rule with bearer_projection_client::check_proxy_grant_fields in bearer_projection::proxy_grant_fields_use_the_original_utf8_byte_lengths
}

}
