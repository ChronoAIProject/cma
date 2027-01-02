use cma_auth::access_gap::*;
use vstd::prelude::*;

verus! {

pub fn check_key_step() {
    let first = key_step(true, Some(401), false);
    let second = key_step(true, Some(401), true);
    let missing = key_step(true, None, false);
    let disabled = key_step(false, None, false);
    assert(disabled is Existing);
    let forbidden = key_step(true, Some(403), false);
    let off = key_step(false, Some(401), false);
    assert(first is Renew && missing is Wait && forbidden is Existing && off is Existing);
    assert(second is Wait); // checks key_step_rule with access_gap_client::check_key_step in access_gap::only_one_renewal_before_reservation
}

pub fn check_press_step() {
    let absent = press_step(true, false, true, false, false, false);
    let off = press_step(true, true, false, true, true, false);
    let renew = press_step(true, true, true, true, true, false);
    let ready = press_step(true, true, true, true, true, true);
    let ended = press_step(true, true, true, false, false, true);
    assert(absent is Refuse && off is Unavailable && renew is Renew && ready is Wake);
    assert(ended is Fetch); // checks press_step_rule with access_gap_client::check_press_step in access_gap::press_requires_a_person_and_session
}

pub fn check_access_end() {
    let missing = access_end(false, true, true);
    let ordinary = access_end(true, false, false);
    let timeout = access_end(true, false, true);
    assert(missing is MissingService && ordinary is Ordinary);
    assert(timeout is TimedOut); // checks access_end_rule with access_gap_client::check_access_end in access_gap::only_a_waiting_deadline_times_out
}

pub fn check_recheck_handle() {
    let next = recheck_handle(true, true, true, 3, 4);
    let skipped = recheck_handle(true, true, true, 3, 5);
    let replaced = recheck_handle(true, true, false, 3, 4);
    assert(!skipped && !replaced);
    assert(next); // checks recheck_handle_rule with access_gap_client::check_recheck_handle in access_gap::only_one_generation_of_the_same_handle
}

pub fn check_binding_offer() {
    let off = binding_offer(Some(403), Some("exchange_not_allowed"));
    let unknown = binding_offer(Some(401), Some("invalid_request"));
    let fault = binding_offer(Some(503), None);
    let lost = binding_offer(None, None);
    let offered = binding_offer(Some(400), Some("invalid_request"));
    assert(off is Off && unknown is Off && fault is Fault && lost is Fault);
    assert(offered is Offered); // checks binding_offer_rule with access_gap_client::check_binding_offer in access_gap::only_the_exact_missing_input_answer_confirms_an_offer
}

pub fn check_key_access(off: bool, original: bool, confirmed: bool, count: u64) {
    let successor = key_access(KeyObservation::Renewed { off, original, live: true, confirmed });
    assert(off && original ==> successor is KeepFailure);
    assert(!off || !original ==> successor is RetryPreparation); // checks key_access_rule with access_gap_client::check_key_access in access_gap::a_live_successor_saves_only_provisional_consent
    let missing = key_access(KeyObservation::Renewed { off: true, original: false, live: false, confirmed });
    assert(missing is MissingAuthority);

    let active = key_access(KeyObservation::Offer { usage: KeyUse::Maintenance, auth: true });
    let revive = key_access(KeyObservation::Offer { usage: KeyUse::Revive, auth: true });
    let disabled = key_access(KeyObservation::Switch { off: true });
    let saved = key_access(KeyObservation::Receipt(Some(true)));
    let unknown = key_access(KeyObservation::Receipt(None));
    let positive = key_access(KeyObservation::Probe(BindingOffer::Offered));
    let stale = key_access(KeyObservation::Remembered(Some(false)));
    assert(active is Off && revive is CheckSwitch && disabled is Off);
    assert(saved is Offered && unknown is Unavailable && positive is Remember && stale is Unavailable);
    let first = key_access(KeyObservation::Failure { usage: KeyUse::Revive, problem: KeyFailure::MissingConsent,
        offered: true, renewed: false, selected: false });
    let next = key_access(KeyObservation::Failure { usage: KeyUse::Revive, problem: KeyFailure::MissingConsent,
        offered: true, renewed: true, selected: false });
    let broker = key_access(KeyObservation::Failure { usage: KeyUse::Create, problem: KeyFailure::Service,
        offered: true, renewed: false, selected: true });
    let forbidden = key_access(KeyObservation::Scope(Some(403)));
    let refusal = key_access(KeyObservation::Scope(Some(401)));
    assert(first is Renew && next is KeepFailure && broker is CheckScope);
    assert(forbidden is KeepFailure && refusal is Unauthorized);
    let initial = Some(("api-github", "first", RepositoryNeed::PrivateRead));
    let effective = Some(("api-github", "first"));
    let wrong = key_access(KeyObservation::Selection { effective: Some(("other", "first")), initial, github: "api-github", broker: false });
    let exact = key_access(KeyObservation::Selection { effective, initial, github: "api-github", broker: true });
    let replaced = key_access(KeyObservation::Selection { effective: Some(("api-github", "next")), initial, github: "api-github", broker: true });
    let changed = key_access(KeyObservation::Selection { effective, initial: Some(("other", "first", RepositoryNeed::PublicWrite)), github: "api-github", broker: true });
    let cleared = key_access(KeyObservation::Selection { effective: None, initial, github: "api-github", broker: true });
    assert(replaced == KeyAction::Verify(None) && changed == KeyAction::Verify(None) && cleared is Prepare);
    let bad = key_access(KeyObservation::Route { valid: false, attached: true });
    assert(wrong is Unsupported && exact == KeyAction::Verify(Some(RepositoryNeed::PrivateRead)) && bad is InvalidRepository);

    let other = key_access(KeyObservation::Identity { operation: "a", origin: "7", recorded_operation: Some("a"), recorded_origin: Some("8") });
    let waiting = key_access(KeyObservation::Confirmation { state: Some("waiting") });
    let plan = key_access(KeyObservation::Write { operation: KeyOperation::ClaimPrepared, offered: true, missing: false });
    let invalid = key_access(KeyObservation::Write { operation: KeyOperation::Provision, offered: false, missing: true });
    let written = key_access(KeyObservation::Matched { count });
    assert(other is Ignore && waiting is Offered);
    assert(match plan {
        KeyAction::Record { before, protected, reserved, require_lease, .. } =>
            require_lease && before@ == "$lt"@ && reserved@ == "reserved"@ && protected is Some && protected->0@ == "waiting"@,
        _ => false,
    });
    assert(invalid is Ignore && (written is Saved <==> count == 1));
    let lost = key_access(KeyObservation::Revive { failure: ReviveFailure::Missing, write: Some(Some(false)) });
    let error = key_access(KeyObservation::Revive { failure: ReviveFailure::Missing, write: Some(None) });
    let refusal = key_access(KeyObservation::Revive { failure: ReviveFailure::Missing, write: Some(Some(true)) });
    let timeout = key_access(KeyObservation::Outcome { state: Some("waiting"), revive: false, guidance: Some(true), deadline: true });
    let pending = key_access(KeyObservation::Outcome { state: Some("missing"), revive: true, guidance: None, deadline: true });
    assert(pending is ReadGuidance);
    let reason = key_access(KeyObservation::Outcome { state: Some("missing"), revive: true, guidance: Some(true), deadline: true });
    assert(lost is LostClaim && error == KeyAction::RetryAfter(1u64) && refusal is Fatal);
    assert(timeout == KeyAction::End(AccessEnd::TimedOut) && reason == KeyAction::End(AccessEnd::MissingService));
}
}
