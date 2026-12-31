use cma_runtime::manager_ownership_plan::*;
use cma_runtime::observed_owner::{ObservedOwner, OwnerIdentity};

use vstd::prelude::*;

verus! {

fn agent(epoch: u64) -> (owner: ObservedOwner<'static>) ensures owner.protocol == 1, owner.member@ == "instance"@, owner.epoch == epoch, owner.identity matches OwnerIdentity::Agent {agent} && agent@ == "a"@ {
    ObservedOwner { protocol: 1, member: "instance", epoch, identity: OwnerIdentity::Agent { agent: "a" } }
}

use vstd::string::StringSliceAdditionalSpecFns;

pub fn check_path() {
    proof { reveal_strlit("a"); reveal_strlit(""); }
    assert("a".spec_bytes().len() == 1) by (compute);
    assert("".spec_bytes().len() == 0);
    let agent = manager_record_path(ManagerScope::Agent("a"));
    let empty = manager_record_path(ManagerScope::Agent(""));
    let sandbox = manager_record_path(ManagerScope::Sandbox("s"));
    assert((agent matches ManagerRecordPath::HashAgent(name) && name@ == "a"@) && empty is Refuse && (sandbox matches ManagerRecordPath::Literal(name) && name@ == "sandbox.json"@)); // checks manager_record_path_rule as manager-path with manager_ownership_plan_client::check_path in manager_ownership_plan::manager_record_path_contract
}

pub fn check_capacity() {
    let free = manager_gate_full(4095);
    let full = manager_gate_full(4096);
    assert(!free && full); // checks manager_gate_full_rule as manager-capacity with manager_ownership_plan_client::check_capacity in manager_ownership_plan::manager_gate_full_contract
}

pub fn check_inspect() {
    let held = manager_inspect_gate(2);
    let unheld = manager_inspect_gate(1);
    assert(!held && unheld); // checks manager_inspect_gate_rule as manager-inspect with manager_ownership_plan_client::check_inspect in manager_ownership_plan::manager_inspect_gate_contract
}

pub fn check_limit() {
    let room = manager_challenge_limit(15);
    let full = manager_challenge_limit(16);
    assert(room && !full); // checks manager_challenge_limit_rule as manager-limit with manager_ownership_plan_client::check_limit in manager_ownership_plan::manager_challenge_limit_contract
}

pub fn check_live() {
    let before = manager_live_deadline(Some(1));
    let at = manager_live_deadline(Some(0));
    let after = manager_live_deadline(None);
    assert(before && !at && !after); // checks manager_live_deadline_rule as manager-live with manager_ownership_plan_client::check_live in manager_ownership_plan::manager_live_deadline_contract
}

pub fn check_refresh() {
    let owner = agent(7);
    let current = manager_refresh(Some(owner), owner, true, false, true);
    let retired = manager_refresh(Some(owner), owner, true, true, true);
    let foreign = manager_refresh(Some(owner), agent(8), true, false, true);
    assert(current && !retired && !foreign); // checks manager_refresh_rule as manager-refresh with manager_ownership_plan_client::check_refresh in manager_ownership_plan::manager_refresh_contract
}

pub fn check_challenge() {
    let owner = agent(7);
    let read = manager_challenge(owner, owner, None);
    let admitted = manager_challenge(owner, owner, Some(Some(1)));
    let stale = manager_challenge(owner, owner, Some(Some(0)));
    let foreign = manager_challenge(owner, agent(8), None);
    assert(read == ManagerChallenge::ReadClock && admitted == ManagerChallenge::Confirm && stale == ManagerChallenge::Refuse && foreign == ManagerChallenge::Refuse); // checks manager_challenge_rule as manager-challenge with manager_ownership_plan_client::check_challenge in manager_ownership_plan::manager_challenge_contract
}

pub fn check_revision() {
    let owner = agent(7);
    let renew = manager_confirm_revision(9, Some(owner), owner, true);
    let replace = manager_confirm_revision(9, Some(owner), agent(8), true);
    let over = manager_confirm_revision(u64::MAX, None, owner, false);
    assert(renew == Some(9u64) && replace == Some(10u64) && over.is_none()); // checks manager_confirm_revision_rule as manager-revision with manager_ownership_plan_client::check_revision in manager_ownership_plan::manager_confirm_revision_contract
}

pub fn check_confirm() {
    let record = manager_confirm_record(7u64, 9);
    assert(record.owner == 7 && record.required && !record.retired && record.revision == 9); // checks manager_confirm_record_rule as manager-confirm with manager_ownership_plan_client::check_confirm in manager_ownership_plan::manager_confirm_record_contract
}

pub fn check_revoke() {
    let retired = manager_revoke_record(7u64, 9);
    let over = manager_revoke_record(7u64, u64::MAX);
    assert((retired matches Some(record) && record.owner == 7 && record.required && record.retired && record.revision == 10) && over.is_none()); // checks manager_revoke_record_rule as manager-revoke with manager_ownership_plan_client::check_revoke in manager_ownership_plan::manager_revoke_record_contract
}

pub fn check_persist() {
    let first = manager_persist_confirmation(false);
    let refresh = manager_persist_confirmation(true);
    assert(first && !refresh); // checks manager_persist_confirmation_rule as manager-persist with manager_ownership_plan_client::check_persist in manager_ownership_plan::manager_persist_confirmation_contract
}

pub fn check_failure() {
    let saved = manager_publish_failure::<u64, u64>(7, Ok(()));
    let failed = manager_publish_failure(7u64, Err(9u64));
    assert(saved.is_ok() && (failed matches Err((error, plan)) && error == 9 && plan@[0] == ManagerPublicationEffect::RetainRecord(7u64) && plan@[1] is ClearDeadline && plan@[2] is ClearChallenges && plan@[3] is Notify)); // checks manager_publish_failure_rule as manager-failure with manager_ownership_plan_client::check_failure in manager_ownership_plan::manager_publish_failure_contract
}

pub fn check_watermark() {
    let absent = manager_watermark::<u64>(ManagerWatermarkInput::Empty, false);
    let retired = manager_watermark(ManagerWatermarkInput::Sandbox(7u64), true);
    let foreign = manager_watermark::<u64>(ManagerWatermarkInput::Agent, false);
    assert(absent == ManagerWatermark::Absent && retired == ManagerWatermark::Present(7u64, true) && foreign == ManagerWatermark::Refuse); // checks manager_watermark_rule as manager-watermark with manager_ownership_plan_client::check_watermark in manager_ownership_plan::manager_watermark_contract
}

pub fn check_session_agent() {
    let same = manager_session_agent("a", Some("a"));
    let foreign = manager_session_agent("a", Some("b"));
    let absent = manager_session_agent("a", None);
    assert(same && !foreign && absent); // checks manager_session_agent_rule as manager-session-agent with manager_ownership_plan_client::check_session_agent in manager_ownership_plan::manager_session_agent_contract
}

pub fn check_scope() {
    let same = manager_scope(ManagerScope::Agent("a"), agent(7));
    let foreign = manager_scope(ManagerScope::Agent("b"), agent(7));
    let sandbox = manager_scope(ManagerScope::Sandbox("a"), agent(7));
    assert(same && !foreign && !sandbox); // checks manager_scope_rule as manager-scope with manager_ownership_plan_client::check_scope in manager_ownership_plan::manager_scope_contract
}

pub fn check_deadline() {
    let prior = manager_deadline_source(true, Some(1));
    let equal = manager_deadline_source(true, Some(0));
    let fresh = manager_deadline_source(false, Some(1));
    assert(prior == ManagerDeadline::Prior && equal == ManagerDeadline::Challenge && fresh == ManagerDeadline::Challenge); // checks manager_deadline_source_rule as manager-deadline with manager_ownership_plan_client::check_deadline in manager_ownership_plan::manager_deadline_source_contract
}

}
