use cma_auth::access_request::*;
use cma_auth::person_access::*;
use vstd::prelude::*;

verus! {

pub fn check_request_step() {
    use cma_auth::access_request::RequestEvent::*;
    let denied = request_step(Verified(Verification::Rejected));
    let caller = request_step(Bearer { token: true, agent_key: false, agent_origin: true, personal: None });
    let key = request_step(Bearer { token: true, agent_key: true, agent_origin: false, personal: None });
    let personal = request_step(Bearer { token: true, agent_key: false, agent_origin: false, personal: None });
    let closed = request_step(Standing(Operation::WaitingRead, AccountState::Closed));
    let unread = request_step(Standing(Operation::Create, AccountState::Unread));
    let open = request_step(Standing(Operation::Create, AccountState::Open));
    let failed = request_step(Refreshed(false));
    let refreshed = request_step(Refreshed(true));
    let absent = request_step(Waiting(None));
    let pending = request_step(Mark(Operation::Create, AccountState::Open));
    let agent = request_step(Proxy { stored: StoredAccess::Absent, person: false, session: false, turn: false, waiting: false, forwarded: true });
    assert(denied is Skip && caller == RequestStep::As(Caller::Agent));
    assert(key == RequestStep::As(Caller::Agent) && personal is CheckPersonal);
    assert(absent is Skip && closed is Closed && pending is CheckStanding);
    assert(unread is StandingFailure && open is ReadOffer && failed is Unavailable && refreshed is ReadOffer);

    let operation = Operation::Create;
    let reply = request_step(Reply(operation, FetchAnswer::ConsentNeeded));
    assert(reply == RequestStep::After(AfterFetch::AskConsent));
    if let RequestStep::After(AfterFetch::AskConsent) = reply {
        let winner = request_step(Guidance { operation, winner: true, link: true });
        assert(winner is UseWinner);
    }
    let poll = Operation::WaitingRead;
    let consent = request_step(Reply(poll, FetchAnswer::ConsentNeeded));
    let person = request_step(Reply(poll, FetchAnswer::PersonNeeded));
    let isolated = request_step(Guidance { operation: poll, winner: true, link: true });
    assert(consent == RequestStep::After(AfterFetch::Continue) && person == RequestStep::After(AfterFetch::Continue));
    assert(isolated is Skip);
    let crossed = request_step(Begin { operation, caller: Caller::Person, stored: StoredAccess::UsedUp,
        verified: "one", requested: "one", row_subject: Some("two"), has_id: false });
    proof {
        reveal_strlit("one"); reveal_strlit("two");
        assert("one"@[0] == 'o' && "two"@[0] == 't');
    }
    assert(crossed is Skip);
    assert(agent is CheckKey); // checks request_step_rule with access_request_client::check_request_step in access_request::forwarded_evidence_precedes_acquisition_and_a_winner_precedes_guidance
}

pub fn check_press_action() {
    use cma_auth::access_request::PressEvent::*;
    let body = press_action(Body(Some(1)));
    let cold = press_action(Session(false));
    let token = Some((true, true));
    let renew = press_action(Access { off: false, token, renewal: Some(Renewal::Handle), attempted: false });
    let live = press_action(Access { off: false, token, renewal: Some(Renewal::Absent), attempted: false });
    let lost = press_action(Published { token: Some((true, false)), same_handle: true });
    let resource = press_action(Headers { proof_required: false, identity: true, resource: true });
    let headers = press_action(Headers { proof_required: false, identity: true, resource: false });
    let credential = press_action(Credential { token: true, verifier: true });
    let disabled = press_action(Provider(false));
    let provider = press_action(Provider(true));
    let admitted = press_action(Off(false));
    let empty = press_action(Row { failed: false, owner: "owner", subject: None, valid: false });
    let invalid = press_action(Row { failed: false, owner: "owner", subject: Some("owner"), valid: false });
    assert(headers is ReadCredential && credential is CheckProvider && disabled is Unavailable);
    assert(provider is ReadOffer && admitted == PressAction::EmptyBody(2));
    assert(empty is Check && invalid is Unavailable);
    assert(body is InvalidBody && cold is Deny && renew is Renew && live is VerifyLive && lost is Unavailable);
    assert(resource is Deny); // checks press_action_rule with access_request_client::check_press_action in access_request::a_press_checks_its_headers_before_mode_and_renews_once
}

pub fn check_waiting_evidence(id: &str, owner: &str, status: &str, service: &str,
    stored_id: &str, stored_owner: &str, stored_status: &str, services: &[String],
    repository_access: bool, repository_scope_repair: bool) {
    let absent = waiting_evidence(id, owner, status, service, None);
    let empty = waiting_evidence(id, owner, status, service, Some(WaitingRow {
        id: stored_id, owner: stored_owner, status: stored_status, connection: None,
    }));
    let allowed = waiting_evidence(id, owner, status, service, Some(WaitingRow {
        id: stored_id, owner: stored_owner, status: stored_status,
        connection: Some(WaitingConnection { services, repository_access, repository_scope_repair }),
    }));
    assert(!absent && !empty);
    assert(allowed ==> stored_owner@ == owner@); // checks waiting_evidence_rule with access_request_client::check_waiting_evidence in access_request::only_the_exact_waiting_row_for_one_service_allows_the_mark
    assert(allowed ==> stored_id@ == id@ && stored_status@ == status@);
    assert(allowed ==> services@.len() == 1 && services@[0]@ == service@);
    assert(allowed ==> !repository_access && !repository_scope_repair);
    assert(stored_id@ == id@ && stored_owner@ == owner@ && stored_status@ == status@
        && services@.len() == 1 && services@[0]@ == service@
        && !repository_access && !repository_scope_repair ==> allowed);
}

}
