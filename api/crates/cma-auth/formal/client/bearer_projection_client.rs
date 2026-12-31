use cma_auth::custody_rules::*;
use cma_types::StoreError;
use vstd::string::StringSliceAdditionalSpecFns;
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

}
