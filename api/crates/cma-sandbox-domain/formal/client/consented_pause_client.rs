use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::store::consented_pause::{
    check_consent_request, consent_activity, consent_header, ConsentActivity, ConsentLog,
};
use cma_sandbox_domain::store::SandboxStoreError;
use vstd::prelude::*;

verus! {

pub fn check_consent_request_order(time: Option<u64>, stored: &str, owner: &str) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let valid = check_consent_request(Some(1), "a", "a");
    let both_bad = check_consent_request(None, "a", "b");
    assert(valid == Ok(1) && match both_bad {
        Err(SandboxStoreError::InvalidTransaction(message)) => message@ == "consented pause time is invalid"@,
        _ => false,
    });
    let wrong_owner = check_consent_request(Some(1), "a", "b");
    assert(match wrong_owner { // checks consent_request_rule with consented_pause_client::check_consent_request_order in store_cases::consented_pause_checks_exact_owner_and_log_head
        Err(SandboxStoreError::InvalidTransaction(message)) => message@ == "consented pause owner differs"@,
        _ => false,
    });
    let result = check_consent_request(time, stored, owner);
    assert(result is Ok <==> time is Some && stored@ == owner@);
    assert(result is Ok ==> result->Ok_0 == time->0);
}

pub fn check_consent_header(status: SandboxStatus, agents: usize) {
    let live = consent_header(SandboxStatus::Active, 1);
    let empty = consent_header(SandboxStatus::Active, 0);
    let paused = consent_header(SandboxStatus::Paused, 1);
    assert(live && !empty && !paused); // checks consent_header_rule with consented_pause_client::check_consent_header in store_cases::consented_pause_checks_exact_owner_and_log_head
    let result = consent_header(status, agents);
    assert(result <==> status is Active && agents != 0);
}

pub fn check_consent_activity(row: &ConsentActivity<'_>, now: u64) {
    proof {
        reveal_strlit("a");
        vstd::string::is_ascii_spec_bytes("a");
    }
    let idle = ConsentActivity {
        agent: "a", status: AgentStatus::Ready, active_turn: None, work_pending: false,
        stop_requested: false, queued: false, conversation: Some("a"), generation: Some(1),
        sequence: 1, log: Some(ConsentLog { agent: "a", sequence: 1, appended: Some(10) }),
    };
    let at_head = consent_activity(&idle, 10);
    let future = consent_activity(&idle, 9);
    assert(at_head && !future); // checks consent_activity_rule with consented_pause_client::check_consent_activity in store_cases::consented_pause_checks_exact_owner_and_log_head
    let result = consent_activity(row, now);
    assert(result ==> row.active_turn is None && !row.queued && !row.work_pending && !row.stop_requested);
    assert(result ==> row.log is Some && row.log->0.sequence == row.sequence && row.sequence > 0);
    assert(result ==> row.log->0.appended is Some && row.log->0.appended->0 <= now);
}

}
