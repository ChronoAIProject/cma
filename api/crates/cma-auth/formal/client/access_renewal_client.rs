use cma_auth::access_renewal::*;
use vstd::prelude::*;
use cma_auth::person_access::AccessIdentity;

verus! {

pub fn check_renewal_step() {
    let answer0 = renewal_step(RenewalPoint::Conflict { attempts: 31 });
    assert(answer0 is Ordinary);
    let answer1 = renewal_step(RenewalPoint::Conflict { attempts: 32 });
    assert(answer1 is Propagate);
    let answer2 = renewal_step(RenewalPoint::Clock { present: true, remaining_nanos: Some(60_000_000_000), renewable: true });
    assert(answer2 is Ordinary);
    let answer3 = renewal_step(RenewalPoint::Clock { present: true, remaining_nanos: Some(60_000_000_000), renewable: false });
    assert(answer3 is Skip);
    let observation4 = renewal_step(RenewalPoint::Clock { present: true, remaining_nanos: Some(60_000_000_001), renewable: true });
    assert(observation4 is Skip);
    let observation5 = renewal_step(RenewalPoint::Clock { present: true, remaining_nanos: Some(0), renewable: false });
    assert(observation5 is Ordinary);
    let observation6 = renewal_step(RenewalPoint::Clock { present: true, remaining_nanos: Some(1), renewable: false });
    assert(observation6 is Skip);
    let observation7 = renewal_step(RenewalPoint::Clock { present: true, remaining_nanos: None, renewable: false });
    assert(observation7 is Ordinary);
    let observation8 = renewal_step(RenewalPoint::Clock { present: false, remaining_nanos: None, renewable: true });
    assert(observation8 is Skip);
    let observation9 = renewal_step(RenewalPoint::Start { forced: true, renewable: false, provider: true, due: None });
    assert(observation9 is Skip);
    let observation10 = renewal_step(RenewalPoint::Start { forced: true, renewable: true, provider: false, due: None });
    assert(observation10 is Force);
    let observation11 = renewal_step(RenewalPoint::Start { forced: false, renewable: true, provider: true, due: None });
    assert(observation11 is CheckDue);
    let observation12 = renewal_step(RenewalPoint::Start { forced: false, renewable: true, provider: false, due: None });
    assert(observation12 is CheckDue);
    let answer4 = renewal_step(RenewalPoint::Start { forced: false, renewable: false, provider: true, due: Some(true) });
    assert(answer4 is Ordinary);
    let answer5 = renewal_step(RenewalPoint::Start { forced: false, renewable: true, provider: false, due: Some(true) });
    assert(answer5 is Skip);
    let answer6 = renewal_step(RenewalPoint::Start { forced: true, renewable: false, provider: true, due: Some(true) });
    assert(answer6 is Skip);
    let answer7 = renewal_step(RenewalPoint::Start { forced: true, renewable: true, provider: false, due: Some(false) });
    assert(answer7 is Force);
    let answer8 = renewal_step(RenewalPoint::First { handle: false });
    assert(answer8 is Skip);
    let answer9 = renewal_step(RenewalPoint::First { handle: true });
    assert(answer9 is Force);
    let answer10 = renewal_step(RenewalPoint::Refused { owner: false, same: false, renewable: true });
    assert(answer10 is WrongOwner);
    let answer11 = renewal_step(RenewalPoint::Refused { owner: true, same: true, renewable: false });
    assert(answer11 is Skip);
    let answer12 = renewal_step(RenewalPoint::Refused { owner: true, same: true, renewable: true });
    assert(answer12 is Force);
    let answer13 = renewal_step(RenewalPoint::Refused { owner: true, same: false, renewable: false });
    assert(answer13 is Adopt);
    let observation23 = renewal_step(RenewalPoint::Acquire { handle: true, off: None, forced: true, token: true });
    assert(observation23 is CheckOffer);
    let observation24 = renewal_step(RenewalPoint::Acquire { handle: false, off: None, forced: false, token: true });
    assert(observation24 is Invalidate);
    let observation25 = renewal_step(RenewalPoint::Acquire { handle: false, off: None, forced: true, token: true });
    assert(observation25 is Ordinary);
    let observation26 = renewal_step(RenewalPoint::Acquire { handle: true, off: Some(false), forced: true, token: true });
    assert(observation26 is Ordinary);
    let answer14 = renewal_step(RenewalPoint::Acquire { handle: true, off: Some(true), forced: false, token: true });
    assert(answer14 is Skip);
    let answer15 = renewal_step(RenewalPoint::Acquire { handle: false, off: Some(true), forced: false, token: true });
    assert(answer15 is Invalidate);
    let answer16 = renewal_step(RenewalPoint::Resolve { ended: true, token: true });
    assert(answer16 is Invalidate);
    let answer17 = renewal_step(RenewalPoint::Resolve { ended: false, token: true });
    assert(answer17 is Ordinary);
    let observation31 = renewal_step(RenewalPoint::Reread { replaced: true, advanced: false, failed: true, handle: true, off: None });
    assert(observation31 is Adopt);
    let observation32 = renewal_step(RenewalPoint::Reread { replaced: false, advanced: true, failed: true, handle: true, off: None });
    assert(observation32 is Adopt);
    let observation33 = renewal_step(RenewalPoint::Reread { replaced: false, advanced: false, failed: false, handle: true, off: None });
    assert(observation33 is Propagate);
    let observation34 = renewal_step(RenewalPoint::Reread { replaced: false, advanced: false, failed: true, handle: false, off: None });
    assert(observation34 is Propagate);
    let observation35 = renewal_step(RenewalPoint::Reread { replaced: false, advanced: false, failed: true, handle: true, off: None });
    assert(observation35 is CheckOffer);
    let observation36 = renewal_step(RenewalPoint::Reread { replaced: false, advanced: false, failed: true, handle: true, off: Some(false) });
    assert(observation36 is Propagate);
    let answer18 = renewal_step(RenewalPoint::Reread { replaced: false, advanced: false, failed: false, handle: true, off: Some(true) });
    assert(answer18 is Propagate);
    let answer19 = renewal_step(RenewalPoint::Reread { replaced: false, advanced: false, failed: true, handle: true, off: Some(true) });
    assert(answer19 is Adopt); // checks renewal_step_rule with access_renewal_client::check_renewal_step in access_renewal::renewal_respects_the_source_and_the_latest_owner
}

pub fn check_lease_update() {
    let observation0 = lease_update(false, true, true, None, (true, true), true, None);
    assert(observation0 is Lost);
    let observation1 = lease_update(true, false, true, None, (true, true), true, None);
    assert(observation1 is Lost);
    let observation2 = lease_update(true, true, false, None, (true, true), true, None);
    assert(observation2 is Lost);
    let observation3 = lease_update(true, true, true, None, (false, false), true, None);
    assert(observation3 is CheckExpiry);
    let answer0 = lease_update(true, true, true, Some(true), (true, true), true, Some(true));
    assert(answer0 is Install);
    let answer1 = lease_update(true, true, true, Some(true), (true, true), false, Some(true));
    assert(answer1 is Handover);
    let answer2 = lease_update(true, true, true, Some(true), (true, true), false, Some(false));
    assert(answer2 is MissingToken);
    let answer3 = lease_update(true, true, true, Some(true), (true, true), false, None);
    assert(answer3 is Clear);
    let answer4 = lease_update(false, true, true, Some(true), (true, true), true, None);
    assert(answer4 is Lost);
    let answer5 = lease_update(true, false, true, Some(true), (true, true), true, None);
    assert(answer5 is Lost);
    let answer6 = lease_update(true, true, false, Some(true), (true, true), true, None);
    assert(answer6 is Lost);
    let answer7 = lease_update(true, true, true, Some(true), (false, true), true, None);
    assert(answer7 is Exhausted);
    let answer8 = lease_update(true, true, true, Some(true), (true, false), false, None);
    assert(answer8 is Exhausted);
    let answer9 = lease_update(true, true, true, Some(false), (false, false), true, None);
    assert(answer9 is Lost); // checks lease_update_rule with access_renewal_client::check_lease_update in access_renewal::only_the_live_holder_can_replace_the_generation
}

pub fn check_verification_step() {
    let answer0 = verification_step(VerificationPoint::Record { handle: true, token: false, fenced: false });
    assert(answer0 is MissingToken);
    let answer1 = verification_step(VerificationPoint::Record { handle: false, token: false, fenced: false });
    assert(answer1 is Refuse);
    let answer2 = verification_step(VerificationPoint::Record { handle: true, token: true, fenced: true });
    assert(answer2 is Return);
    let answer3 = verification_step(VerificationPoint::Usable { live: false, blank: false });
    assert(answer3 is Refuse);
    let answer4 = verification_step(VerificationPoint::Usable { live: true, blank: true });
    assert(answer4 is Refuse);
    let answer5 = verification_step(VerificationPoint::Usable { live: true, blank: false });
    assert(answer5 is Token);
    let answer6 = verification_step(VerificationPoint::Capture { valid: true, handle: true, usable: false });
    assert(answer6 is Binding);
    let answer7 = verification_step(VerificationPoint::Capture { valid: true, handle: false, usable: false });
    assert(answer7 is Refuse);
    let answer8 = verification_step(VerificationPoint::Capture { valid: true, handle: false, usable: true });
    assert(answer8 is Token);
    let answer9 = verification_step(VerificationPoint::Submission { changed: true, handle: false });
    assert(answer9 is Return);
    let answer10 = verification_step(VerificationPoint::Submission { changed: true, handle: true });
    assert(answer10 is Reread);
    let answer11 = verification_step(VerificationPoint::Successor { owner: true, handle: true, successor: true, live: true, usable: true, budget: true });
    assert(answer11 is Verify);
    let answer12 = verification_step(VerificationPoint::Successor { owner: true, handle: true, successor: true, live: true, usable: true, budget: false });
    assert(answer12 is Refuse);
    let observation13 = verification_step(VerificationPoint::Open { owner: false, usable: None });
    assert(observation13 is Refuse);
    let answer13 = verification_step(VerificationPoint::Open { owner: false, usable: Some(false) });
    assert(answer13 is Refuse);
    let observation15 = verification_step(VerificationPoint::Open { owner: true, usable: None });
    assert(observation15 is CheckToken);
    let observation16 = verification_step(VerificationPoint::Open { owner: true, usable: Some(true) });
    assert(observation16 is Verify);
    let answer14 = verification_step(VerificationPoint::Open { owner: true, usable: Some(false) });
    assert(answer14 is Retained);
    let answer15 = verification_step(VerificationPoint::Lookup { read: false, poll: true, ordinary: false });
    assert(answer15 is Profile);
    let answer16 = verification_step(VerificationPoint::Lookup { read: false, poll: true, ordinary: true });
    assert(answer16 is Poll);
    let answer17 = verification_step(VerificationPoint::Failure { publication: true, rejected: true, transient: false, limited: false, incomplete: false });
    assert(answer17 is PublicationChanged);
    let answer18 = verification_step(VerificationPoint::Failure { publication: false, rejected: true, transient: false, limited: false, incomplete: false });
    assert(answer18 is Rejected);
    let answer19 = verification_step(VerificationPoint::Failure { publication: false, rejected: false, transient: true, limited: false, incomplete: false });
    assert(answer19 is Retry);
    let answer20 = verification_step(VerificationPoint::Failure { publication: false, rejected: false, transient: false, limited: true, incomplete: false });
    assert(answer20 is Retry);
    let answer21 = verification_step(VerificationPoint::Failure { publication: false, rejected: false, transient: false, limited: false, incomplete: true });
    assert(answer21 is Retry);
    let answer22 = verification_step(VerificationPoint::Failure { publication: false, rejected: false, transient: false, limited: false, incomplete: false });
    assert(answer22 is Refuse);
    let answer23 = verification_step(VerificationPoint::Evidence { owner: false, active: true, ordinary: true, led: true });
    assert(answer23 is Invalidate);
    let answer24 = verification_step(VerificationPoint::Evidence { owner: true, active: true, ordinary: false, led: true });
    assert(answer24 == (VerificationStep::Delegate { remember: false }));
    let answer25 = verification_step(VerificationPoint::Evidence { owner: true, active: false, ordinary: true, led: true });
    assert(answer25 == (VerificationStep::Inactive { remember: true }));
    let answer26 = verification_step(VerificationPoint::Custody { delegated: true, request: true, receipt: true });
    assert(answer26 is Check);
    let answer27 = verification_step(VerificationPoint::Custody { delegated: false, request: true, receipt: true });
    assert(answer27 is Require);
    let answer28 = verification_step(VerificationPoint::Custody { delegated: false, request: true, receipt: false });
    assert(answer28 is Return);
    let answer29 = verification_step(VerificationPoint::Verified { live: false });
    assert(answer29 is Refuse); // checks verification_step_rule with access_renewal_client::check_verification_step in renewal_verification::only_a_live_successor_survives_the_submission_recheck
}

pub fn check_exchange_step() {
    let answer0 = exchange_step(ExchangePoint::Response { status: 429, handle: true });
    assert(answer0 is Limited);
    let answer1 = exchange_step(ExchangePoint::Response { status: 502, handle: true });
    assert(answer1 is Transient);
    let answer2 = exchange_step(ExchangePoint::Response { status: 503, handle: false });
    assert(answer2 is Transient);
    let answer3 = exchange_step(ExchangePoint::Response { status: 400, handle: true });
    assert(answer3 is Handle);
    let answer4 = exchange_step(ExchangePoint::Response { status: 400, handle: false });
    assert(answer4 is ReadError);
    let answer5 = exchange_step(ExchangePoint::Response { status: 200, handle: false });
    assert(answer5 is CheckHeader);
    let answer6 = exchange_step(ExchangePoint::Response { status: 299, handle: false });
    assert(answer6 is CheckHeader);
    let answer7 = exchange_step(ExchangePoint::Response { status: 300, handle: false });
    assert(answer7 is Unavailable);
    let answer8 = exchange_step(ExchangePoint::ContentType { multipart: None });
    assert(answer8 is ReadToken);
    let answer9 = exchange_step(ExchangePoint::ContentType { multipart: Some(None) });
    assert(answer9 is Invalid);
    let answer10 = exchange_step(ExchangePoint::ContentType { multipart: Some(Some(false)) });
    assert(answer10 is ReadToken);
    let answer11 = exchange_step(ExchangePoint::ContentType { multipart: Some(Some(true)) });
    assert(answer11 is Invalid);
    let answer12 = exchange_step(ExchangePoint::Refusal { invalid_grant: true });
    assert(answer12 is End);
    let answer13 = exchange_step(ExchangePoint::Refusal { invalid_grant: false });
    assert(answer13 is Unavailable);
    let answer14 = exchange_step(ExchangePoint::Token { access_blank: true, refresh_blank: true, zero_lifetime: true, refresh: true });
    assert(answer14 is EmptyAccess);
    let answer15 = exchange_step(ExchangePoint::Token { access_blank: false, refresh_blank: false, zero_lifetime: true, refresh: false });
    assert(answer15 is Unusable);
    let answer16 = exchange_step(ExchangePoint::Token { access_blank: false, refresh_blank: false, zero_lifetime: false, refresh: true });
    assert(answer16 is Replace);
    let answer17 = exchange_step(ExchangePoint::Token { access_blank: false, refresh_blank: false, zero_lifetime: false, refresh: false });
    assert(answer17 is Retain); // checks exchange_step_rule with access_renewal_client::check_exchange_step in renewal_verification::provider_errors_precede_the_grant_and_token_defaults
}

pub fn check_renewal_source() {
    proof { reveal_strlit(""); reveal_strlit("credential"); }
    let empty = renewal_source(Some(""), true);
    let present = renewal_source(Some("credential"), true);
    let absent = renewal_source(None, false);
    assert(present is SignIn);
    assert(absent is Absent);
    assert(empty is Handle); // checks renewal_source_rule with access_renewal_client::check_renewal_source in access_renewal::a_blank_refresh_value_yields_to_the_binding
}

pub fn check_startup_matches() {
    let key = [1u8];
    let token = AccessIdentity::Token { generation: 1, access: &key };
    let later = AccessIdentity::Token { generation: 2, access: &key };
    let kept = startup_matches("owner", "owner", "row", token, Some(("row", token)));
    let changed = startup_matches("owner", "owner", "row", token, Some(("row", later)));
    let missing = startup_matches("owner", "owner", "row", token, None);
    assert(kept && !changed);
    assert(!missing); // checks startup_matches_rule with access_renewal_client::check_startup_matches in access_renewal::a_startup_identity_requires_a_current_capture
}

pub fn check_binding_evidence() {
    let empty = binding_evidence(200, Some((true, true)), Some(true), None, Some(300), false);
    let space = binding_evidence(200, Some((false, false)), Some(true), None, Some(300), false);
    let ok = binding_evidence(200, Some((false, true)), Some(true),
        Some("urn:ietf:params:oauth:token-type:access_token"), Some(300), false);
    let contradiction = binding_evidence(400, Some((true, true)), None, None, None, false);
    let ended = binding_evidence(400, None, None, None, None, false);
    assert(!empty && !space && !ended);
    assert(contradiction && ok); // checks binding_evidence_rule with access_renewal_client::check_binding_evidence in access_renewal::empty_access_still_contradicts_a_grant_refusal
}

pub fn check_fencing_fields() {
    proof { reveal_strlit("row"); reveal_strlit(""); }
    let absent = fencing_fields("", None, true);
    let invalid = fencing_fields("row", Some(("", true)), false);
    assert(!absent.0 && absent.1.is_none());
    assert(invalid.0 && invalid.1.is_some());
    assert(invalid.1.unwrap() == (false, true, false)); // checks fencing_fields_rule with access_renewal_client::check_fencing_fields in access_renewal::a_bad_lease_is_not_an_absent_lease
}

}
