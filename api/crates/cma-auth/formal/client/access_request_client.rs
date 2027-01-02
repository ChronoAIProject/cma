use cma_auth::access_request::*;
use cma_auth::person_access::*;
use vstd::prelude::*;

verus! {

pub fn check_request_step() {
    use cma_auth::access_request::RequestEvent::*;
    let denied = request_step(Verified(Verification::Rejected));
    let caller = request_step(Bearer { token: true, agent_key: false, agent_origin: true, personal: true });
    let closed = request_step(Standing(Operation::WaitingRead, AccountState::Closed, false));
    let absent = request_step(Waiting(None));
    let pending = request_step(Mark(Operation::Create, AccountState::Open));
    let winner = request_step(Guidance { winner: true, link: true });
    let agent = request_step(Proxy { working: false, person: false, session: false, turn: false, waiting: false, forwarded: true });
    assert(denied is Skip && caller == RequestStep::As(Caller::Agent));
    assert(absent is Skip && closed is Closed && pending is CheckStanding && winner is UseWinner);
    assert(agent is CheckKey); // checks request_step_rule with access_request_client::check_request_step in access_request::forwarded_evidence_precedes_acquisition_and_a_winner_precedes_guidance
}

pub fn check_press_action() {
    use cma_auth::access_request::PressEvent::*;
    let body = press_action(Body(Some(1)));
    let cold = press_action(Session(false));
    let renew = press_action(Access { off: false, working: true, renewable: true, attempted: false });
    let live = press_action(Access { off: false, working: true, renewable: false, attempted: false });
    let lost = press_action(Published { usable: false, same_handle: true });
    let resource = press_action(Headers { unverified: false, resource: true, token: true, verifier: true, provider: false, off: true });
    assert(body is InvalidBody && cold is Deny && renew is Renew && live is VerifyLive && lost is Unavailable);
    assert(resource is Deny); // checks press_action_rule with access_request_client::check_press_action in access_request::a_press_checks_its_headers_before_mode_and_renews_once
}

}
