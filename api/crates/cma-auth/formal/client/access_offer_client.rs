use cma_auth::access_offer::*;
use cma_auth::person_access::FetchAnswer;
use vstd::prelude::*;

verus! {

pub fn check_refusal_answer() {
    let empty = IssuanceFields {
        binding_id: false, access_token: false, readable: true, refresh_token: false,
        token_type: false, issued_token_type: false, expires_in: false,
    };
    let off = refusal_answer(403, "exchange_not_allowed", empty, false);
    let missing = refusal_answer(409, "consent_required", empty, false);
    let binding = refusal_answer(403, "exchange_not_allowed", IssuanceFields { refresh_token: true, ..empty }, false);
    let renewal = refusal_answer(403, "exchange_not_allowed", IssuanceFields { token_type: true, expires_in: true, ..empty }, false);
    let unreadable = IssuanceFields { readable: false, ..empty };
    let ambiguous = refusal_answer(403, "exchange_not_allowed", unreadable, false);
    let consent = refusal_answer(409, "consent_required", unreadable, true);
    assert(off == Some(FetchAnswer::NotOffered) && missing.is_none());
    assert(binding == Some(FetchAnswer::Unclear) && renewal == Some(FetchAnswer::Unclear));
    assert(ambiguous == Some(FetchAnswer::Unclear) && consent == Some(FetchAnswer::ConsentNeeded)); // checks refusal_answer_rule with access_offer_client::check_refusal_answer in access_offer::only_an_uncontradicted_application_refusal_disables_the_exchange
}

pub fn check_offer_step() {
    use cma_auth::person_access::OfferState;
    use cma_auth::access_gap::BindingOffer;
    use cma_auth::access_offer::OfferEvent::*;
    let edge = offer_step(Ordinary { provider: true, state: OfferState::Offered, age_ns: 600_000_000_000 });
    let absent = offer_step(Read(None));
    let off = offer_step(Off { state: OfferState::Off, age_ns: 600_000_000_000 });
    let stale = offer_step(Off { state: OfferState::Off, age_ns: 600_000_000_001 });
    let jitter = offer_step(Interval(255));
    let probe = offer_step(Probe { off: true, configured: true });
    let fault = offer_step(Probed(Some(503), None));
    let bad = offer_step(Buffer { renewal: false, length: None, range: false, link: false, multipart: false, buffered: 16384, incoming: 1 });
    let unused = offer_step(Finished { answer: Some(FetchAnswer::Fetched), unused: true });
    let renewal = offer_step(Status(Endpoint::Renewal, 403));
    let disabled = offer_step(Ordinary { provider: false, state: OfferState::Offered, age_ns: 0 });
    assert(edge is Permit && absent == OfferStep::Snapshot(OfferState::Unknown, 0));
    assert(off is Permit && stale is Skip && jitter == OfferStep::SleepMillis(295155));
    assert(probe == OfferStep::ProbeResult(BindingOffer::Off, None));
    assert(fault == OfferStep::ProbeResult(BindingOffer::Fault, None));
    assert(bad is Skip && unused is ReturnUnused && renewal is ReadRefusal);
    assert(disabled is Skip); // checks offer_step_rule with access_offer_client::check_offer_step in access_offer::mode_and_age_bound_admission_and_only_definite_answers_replace_it
}

}
