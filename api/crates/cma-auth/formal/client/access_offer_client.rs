use cma_auth::access_offer::*;
use cma_auth::person_access::FetchAnswer;
use vstd::prelude::*;

verus! {

pub fn check_refusal_answer() {
    let empty = IssuanceFields {
        binding_id: false, access_token: false, refresh_token: false,
        token_type: false, issued_token_type: false, expires_in: false,
    };
    let off = refusal_answer(403, "exchange_not_allowed", empty, false);
    let missing = refusal_answer(409, "consent_required", empty, false);
    let binding = refusal_answer(403, "exchange_not_allowed", IssuanceFields { refresh_token: true, ..empty }, false);
    let renewal = refusal_answer(403, "exchange_not_allowed", IssuanceFields { token_type: true, expires_in: true, ..empty }, false);
    assert(off == Some(FetchAnswer::NotOffered) && missing.is_none());
    assert(binding == Some(FetchAnswer::Unclear) && renewal == Some(FetchAnswer::Unclear)); // checks refusal_answer_rule with access_offer_client::check_refusal_answer in access_offer::only_an_uncontradicted_application_refusal_disables_the_exchange
}

}
