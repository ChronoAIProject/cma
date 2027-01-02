use cma_auth::access_renewal::*;
use vstd::prelude::*;

verus! {

pub fn check_renewal_step() {
    let answer0 = renewal_step(RenewalPoint::Clock { present: true, expired: false, near: true, renewable: true });
    assert(answer0 is Ordinary);
    let answer1 = renewal_step(RenewalPoint::Clock { present: true, expired: false, near: true, renewable: false });
    assert(answer1 is Skip);
    let answer2 = renewal_step(RenewalPoint::Start { forced: false, renewable: false, provider: true, due: true });
    assert(answer2 is Ordinary);
    let answer3 = renewal_step(RenewalPoint::Start { forced: false, renewable: true, provider: false, due: true });
    assert(answer3 is Skip);
    let answer4 = renewal_step(RenewalPoint::Start { forced: true, renewable: false, provider: true, due: true });
    assert(answer4 is Skip);
    let answer5 = renewal_step(RenewalPoint::Start { forced: true, renewable: true, provider: false, due: false });
    assert(answer5 is Force);
    let answer6 = renewal_step(RenewalPoint::First { handle: false });
    assert(answer6 is Skip);
    let answer7 = renewal_step(RenewalPoint::First { handle: true });
    assert(answer7 is Force);
    let answer8 = renewal_step(RenewalPoint::Refused { owner: false, same: false, renewable: true });
    assert(answer8 is WrongOwner);
    let answer9 = renewal_step(RenewalPoint::Refused { owner: true, same: true, renewable: false });
    assert(answer9 is Skip);
    let answer10 = renewal_step(RenewalPoint::Refused { owner: true, same: true, renewable: true });
    assert(answer10 is Force);
    let answer11 = renewal_step(RenewalPoint::Refused { owner: true, same: false, renewable: false });
    assert(answer11 is Adopt);
    let answer12 = renewal_step(RenewalPoint::Acquire { handle: true, off: true, forced: false, token: true });
    assert(answer12 is Skip);
    let answer13 = renewal_step(RenewalPoint::Acquire { handle: false, off: true, forced: false, token: true });
    assert(answer13 is Invalidate);
    let answer14 = renewal_step(RenewalPoint::Resolve { ended: true, token: true });
    assert(answer14 is Invalidate);
    let answer15 = renewal_step(RenewalPoint::Resolve { ended: false, token: true });
    assert(answer15 is Ordinary);
    let answer16 = renewal_step(RenewalPoint::Reread { replaced: false, advanced: false, failed: false, handle: true, off: true });
    assert(answer16 is Propagate);
    let answer17 = renewal_step(RenewalPoint::Reread { replaced: false, advanced: false, failed: true, handle: true, off: true });
    assert(answer17 is Adopt); // checks renewal_step_rule with access_renewal_client::check_renewal_step in access_renewal::renewal_respects_the_source_and_the_latest_owner
}

pub fn check_lease_update() {
    let answer0 = lease_update(true, true, true, true, true, true, true);
    assert(answer0 is Install);
    let answer1 = lease_update(true, true, true, true, false, true, true);
    assert(answer1 is Handover);
    let answer2 = lease_update(true, true, true, true, false, true, false);
    assert(answer2 is MissingToken);
    let answer3 = lease_update(true, true, true, true, false, false, true);
    assert(answer3 is Clear);
    let answer4 = lease_update(false, true, true, true, true, false, true);
    assert(answer4 is Lost);
    let answer5 = lease_update(true, false, true, true, true, false, true);
    assert(answer5 is Lost);
    let answer6 = lease_update(true, true, false, true, true, false, true);
    assert(answer6 is Lost);
    let answer7 = lease_update(true, true, true, false, true, false, true);
    assert(answer7 is Lost); // checks lease_update_rule with access_renewal_client::check_lease_update in access_renewal::only_the_live_holder_can_replace_the_generation
}

pub fn check_verification_step() {
    let answer0 = verification_step(VerificationPoint::Capture { valid: true, handle: true, usable: false });
    assert(answer0 is Binding);
    let answer1 = verification_step(VerificationPoint::Capture { valid: true, handle: false, usable: false });
    assert(answer1 is Refuse);
    let answer2 = verification_step(VerificationPoint::Capture { valid: true, handle: false, usable: true });
    assert(answer2 is Token);
    let answer3 = verification_step(VerificationPoint::Submission { changed: true, handle: false });
    assert(answer3 is Return);
    let answer4 = verification_step(VerificationPoint::Submission { changed: true, handle: true });
    assert(answer4 is Reread);
    let answer5 = verification_step(VerificationPoint::Successor { owner: true, handle: true, successor: true, live: true, usable: true, budget: true });
    assert(answer5 is Verify);
    let answer6 = verification_step(VerificationPoint::Successor { owner: true, handle: true, successor: true, live: true, usable: true, budget: false });
    assert(answer6 is Refuse);
    let answer7 = verification_step(VerificationPoint::Open { owner: false, usable: false });
    assert(answer7 is Refuse);
    let answer8 = verification_step(VerificationPoint::Open { owner: true, usable: false });
    assert(answer8 is Retained);
    let answer9 = verification_step(VerificationPoint::Lookup { read: false, poll: true, ordinary: false });
    assert(answer9 is Profile);
    let answer10 = verification_step(VerificationPoint::Lookup { read: false, poll: true, ordinary: true });
    assert(answer10 is Poll);
    let answer11 = verification_step(VerificationPoint::Failure { publication: true, rejected: true, retryable: false });
    assert(answer11 is PublicationChanged);
    let answer12 = verification_step(VerificationPoint::Failure { publication: false, rejected: true, retryable: false });
    assert(answer12 is Rejected);
    let answer13 = verification_step(VerificationPoint::Evidence { owner: false, active: true, ordinary: true, led: true });
    assert(answer13 is Invalidate);
    let answer14 = verification_step(VerificationPoint::Evidence { owner: true, active: true, ordinary: false, led: true });
    assert(answer14 == (VerificationStep::Delegate { remember: false }));
    let answer15 = verification_step(VerificationPoint::Evidence { owner: true, active: false, ordinary: true, led: true });
    assert(answer15 == (VerificationStep::Inactive { remember: true }));
    let answer16 = verification_step(VerificationPoint::Custody { delegated: true, request: true, receipt: true });
    assert(answer16 is Check);
    let answer17 = verification_step(VerificationPoint::Custody { delegated: false, request: true, receipt: true });
    assert(answer17 is Require);
    let answer18 = verification_step(VerificationPoint::Custody { delegated: false, request: true, receipt: false });
    assert(answer18 is Return);
    let answer19 = verification_step(VerificationPoint::Verified { live: false });
    assert(answer19 is Refuse); // checks verification_step_rule with access_renewal_client::check_verification_step in access_renewal::only_a_live_successor_survives_the_submission_recheck
}

pub fn check_exchange_step() {
    let answer0 = exchange_step(ExchangePoint::Response { status: 429, handle: true, multipart: false });
    assert(answer0 is Limited);
    let answer1 = exchange_step(ExchangePoint::Response { status: 502, handle: true, multipart: true });
    assert(answer1 is Transient);
    let answer2 = exchange_step(ExchangePoint::Response { status: 503, handle: false, multipart: false });
    assert(answer2 is Transient);
    let answer3 = exchange_step(ExchangePoint::Response { status: 400, handle: true, multipart: false });
    assert(answer3 is Handle);
    let answer4 = exchange_step(ExchangePoint::Response { status: 400, handle: false, multipart: false });
    assert(answer4 is ReadError);
    let answer5 = exchange_step(ExchangePoint::Response { status: 200, handle: false, multipart: true });
    assert(answer5 is Invalid);
    let answer6 = exchange_step(ExchangePoint::Response { status: 299, handle: false, multipart: false });
    assert(answer6 is ReadToken);
    let answer7 = exchange_step(ExchangePoint::Response { status: 300, handle: false, multipart: false });
    assert(answer7 is Unavailable);
    let answer8 = exchange_step(ExchangePoint::Refusal { invalid_grant: true });
    assert(answer8 is End);
    let answer9 = exchange_step(ExchangePoint::Refusal { invalid_grant: false });
    assert(answer9 is Unavailable);
    let answer10 = exchange_step(ExchangePoint::Token { access_blank: true, refresh_blank: true, zero_lifetime: true, refresh: true });
    assert(answer10 is EmptyAccess);
    let answer11 = exchange_step(ExchangePoint::Token { access_blank: false, refresh_blank: false, zero_lifetime: true, refresh: false });
    assert(answer11 is Unusable);
    let answer12 = exchange_step(ExchangePoint::Token { access_blank: false, refresh_blank: false, zero_lifetime: false, refresh: true });
    assert(answer12 is Replace);
    let answer13 = exchange_step(ExchangePoint::Token { access_blank: false, refresh_blank: false, zero_lifetime: false, refresh: false });
    assert(answer13 is Retain); // checks exchange_step_rule with access_renewal_client::check_exchange_step in access_renewal::provider_errors_precede_the_grant_and_token_defaults
}

}
