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
    let held = may_ask(Some((FetchAnswer::NotKnown, 29)));
    let due = may_ask(Some((FetchAnswer::ConsentNeeded, 0)));
    assert(!held);
    assert(due); // checks may_ask_rule with person_access_client::check_may_ask in person_access::consent_is_rechecked_immediately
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

}
