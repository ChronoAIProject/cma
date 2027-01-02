use cma_auth::person_access::*;
use vstd::prelude::*;

verus! {

pub fn check_renewal() {
    let choice = renewal(true, true);
    let fallback = renewal(false, true);
    assert(fallback is Handle);
    assert(choice is SignIn); // checks renewal_rule with person_access_client::check_renewal in person_access::sign_in_precedes_kept_handle
}

pub fn check_stored_access() {
    let expired = stored_access(true, Renewal::Absent, false);
    let retained = stored_access(true, Renewal::Handle, false);
    assert(expired is UsedUp);
    assert(retained is Working); // checks stored_access_rule with person_access_client::check_stored_access in person_access::a_renewable_row_can_outlive_its_short_token
}

pub fn check_access_step() {
    let closed = access_step(StoredAccess::UsedUp, Caller::Person, Operation::WaitingRead, true, AccountState::Closed);
    let own = access_step(StoredAccess::Absent, Caller::OwnKey, Operation::Create, true, AccountState::Open);
    let away = access_step(StoredAccess::Absent, Caller::Away, Operation::Create, true, AccountState::Open);
    assert(own is Continue && closed is Refuse);
    assert(away is Continue); // checks access_step_rule with person_access_client::check_access_step in person_access::a_job_without_a_session_continues_without_fetching
}

pub fn check_fetch_answer() {
    let unknown = fetch_answer(405, None, false, None);
    let missing = fetch_answer(201, None, true, None);
    let good = fetch_answer(201, None, true, Some(false));
    assert(unknown is NotKnown && good is Fetched);
    assert(missing is Unclear); // checks fetch_answer_rule with person_access_client::check_fetch_answer in person_access::complete_access_requires_an_explicit_unlimited_reply
}

pub fn check_after_fetch() {
    let retry = after_fetch(Operation::WaitingRead, FetchAnswer::Unclear);
    let refuse = after_fetch(Operation::WaitingRead, FetchAnswer::AccountClosed);
    assert(retry is Continue);
    assert(refuse is Refuse); // checks after_fetch_rule with person_access_client::check_after_fetch in person_access::a_poll_only_stops_for_a_closed_account
}

pub fn check_may_ask() {
    let unknown = may_ask(OfferState::Unknown, 0);
    let fresh = may_ask(OfferState::Offered, 0);
    let limit = may_ask(OfferState::Offered, 600_000_000_000);
    assert(!unknown && fresh && limit); // checks may_ask_rule with person_access_client::check_may_ask in person_access::only_a_recent_offer_allows_an_ordinary_exchange
}

pub fn check_off() {
    let off = may_ask(OfferState::Off, 0);
    assert(!off); // checks may_ask_rule as may_ask_off with person_access_client::check_off in person_access::only_a_recent_offer_allows_an_ordinary_exchange definition of person_access::may_ask
}

pub fn check_expired_offer() {
    let stale = may_ask(OfferState::Offered, 600_000_000_001);
    assert(!stale); // checks may_ask_rule as may_ask_expired with person_access_client::check_expired_offer in person_access::only_a_recent_offer_allows_an_ordinary_exchange definition of person_access::may_ask
}

pub fn check_handle_answer() {
    let unclear = handle_answer(400, Some("invalid_grant"), true);
    let ended = handle_answer(400, Some("invalid_grant"), false);
    assert(ended is Ended);
    assert(unclear is Unclear); // checks handle_answer_rule with person_access_client::check_handle_answer in person_access::a_contradictory_grant_cannot_end_access
}

pub fn check_fetched_handle() {
    let insert = fetched_handle(StoredAccess::Absent);
    let replace = fetched_handle(StoredAccess::UsedUp);
    let keep = fetched_handle(StoredAccess::Working);
    assert(insert is Insert && replace is Replace);
    assert(keep is GiveBack); // checks fetched_handle_rule with person_access_client::check_fetched_handle in person_access::publication_keeps_the_existing_working_row
}

pub fn check_unconfirmed_write() {
    let pending = unconfirmed_write("offered", Some(RowState::Absent), Some(RowState::Absent), None);
    let refused = unconfirmed_write("offered", None, Some(RowState::Absent), None);
    let kept = unconfirmed_write("offered", None, Some(RowState::Row { incarnation: "row", revision: 2 }), Some("offered"));
    assert(kept is Stored && refused is GiveBack);
    let row = RowState::Row { incarnation: "row", revision: 2 };
    let late = unconfirmed_write("offered", Some(RowState::Absent), Some(row), Some("other"));
    let lost = unconfirmed_write("offered", None, Some(row), Some("other"));
    let gone = unconfirmed_write("offered", Some(row), Some(RowState::Absent), None);
    proof {
        reveal_strlit("offered");
        reveal_strlit("other");
        assert("offered"@.len() == 7 && "other"@.len() == 5);
    }
    assert(pending is Leave && late is Leave && lost is GiveBack && gone is GiveBack); // checks unconfirmed_write_rule with person_access_client::check_unconfirmed_write in person_access::only_a_displaced_or_refused_write_returns_its_binding
}

pub fn check_service_answer() {
    let initial = service_answer(false, None);
    let allowed = service_answer(true, Some(true));
    let missing = service_answer(true, Some(false));
    let unread = service_answer(true, None);
    assert(initial is AskAccess && allowed is Continue && unread is Retry);
    assert(missing is NameService); // checks service_answer_rule with person_access_client::check_service_answer in person_access::a_missing_service_is_named_after_access_exists
}

pub fn check_ended_source() {
    let kept = ended_source(Renewal::SignIn, true);
    let clear = ended_source(Renewal::Handle, true);
    assert(clear is Clear);
    assert(kept is UseHandle); // checks ended_source_rule with person_access_client::check_ended_source in person_access::only_an_ended_sign_in_can_hand_over
}

pub fn check_may_publish() {
    let kept = may_publish("mark", Some("mark"), false);
    let active = may_publish("mark", Some("mark"), true);
    let gone = may_publish("mark", None, false);
    assert(kept && !gone);
    assert(!active); // checks may_publish_rule with person_access_client::check_may_publish in person_access::publication_needs_the_same_live_mark
}

pub fn check_app_may_end_key() {
    let allowed = app_may_end_key(true, true, true, true, true, Some(StoredAccess::Absent));
    let unread = app_may_end_key(true, true, true, true, true, None);
    let renewable = app_may_end_key(true, true, true, true, true, Some(StoredAccess::Working));
    let lost = app_may_end_key(true, true, true, true, false, Some(StoredAccess::UsedUp));
    assert(allowed && !unread && !lost);
    assert(!renewable); // checks app_may_end_key_rule with person_access_client::check_app_may_end_key in person_access::application_retirement_needs_every_fact_and_conclusive_owner_state
}

pub fn check_complete_row() {
    let complete = complete_row(true, true);
    let incomplete = complete_row(true, false);
    assert(complete);
    assert(!incomplete); // checks complete_row_rule with person_access_client::check_complete_row in person_access::only_a_handle_without_its_token_is_incomplete
}

pub fn check_renew_again() {
    let current = renew_again(Renewal::Handle, false);
    let due = renew_again(Renewal::Handle, true);
    let other = renew_again(Renewal::SignIn, true);
    assert(!current && !other);
    assert(due); // checks renew_again_rule with person_access_client::check_renew_again in person_access::only_a_due_handle_takes_a_second_pass
}

pub fn check_complete_access() {
    let exact = complete_access(false, false, true, 300, true, 5, [true; 5], true);
    let missing = complete_access(false, false, true, 300, true, 5, [true, true, true, true, false], true);
    let long = complete_access(false, false, true, 301, true, 5, [true; 5], true);
    assert(exact && !long);
    assert(!missing); // checks complete_access_rule with person_access_client::check_complete_access in person_access::the_whole_access_response_is_required
}

pub fn check_token_evidence() {
    let success = token_evidence(200, Some(true), Some(true), None, Some(300), false);
    let empty = token_evidence(400, None, None, None, None, false);
    let contradiction = token_evidence(400, Some(false), None, None, None, false);
    assert(success && !empty);
    assert(contradiction); // checks token_evidence_rule with person_access_client::check_token_evidence in person_access::even_an_invalid_token_field_contradicts_a_refusal
}

pub fn check_same_access() {
    let first = [1u8];
    let second = [2u8];
    let binding = AccessIdentity::Binding { id: &first, key: &second };
    let other = AccessIdentity::Binding { id: &first, key: &first };
    let token = AccessIdentity::Token { generation: 1, access: &first };
    let later = AccessIdentity::Token { generation: 2, access: &first };
    let kept = same_access("owner", "owner", "row", "row", binding, binding);
    let changed = same_access("owner", "owner", "row", "row", binding, other);
    let rotated = same_access("owner", "owner", "row", "row", token, later);
    assert(kept && !changed);
    assert(!rotated); // checks same_access_rule with person_access_client::check_same_access in person_access::startup_keeps_the_binding_pair_or_the_exact_token_generation
}

pub fn check_after_return() {
    let absent = after_return(true, false, false);
    let sent = after_return(false, true, false);
    let damaged = after_return(false, false, true);
    let unavailable = after_return(false, false, false);
    assert(absent is Continue && sent is Continue && damaged is Warn);
    assert(unavailable is Retry); // checks after_return_rule with person_access_client::check_after_return in person_access::a_local_failure_retries_until_an_attempt_or_permanent_damage
}

}
