use cma_core_store::agent_restart_receipt::rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn only_an_unchanged_open_agent_keeps_its_connection() {
    let ready = recorded_connection(true, Some(7u64), AgentStatus::Ready);
    let paused = recorded_connection(true, Some(7u64), AgentStatus::Paused);
    let changed = recorded_connection(false, Some(7u64), AgentStatus::Ready);
    let stopped = recorded_connection(true, Some(7u64), AgentStatus::Stopped);
    let absent = recorded_connection::<u64>(true, None, AgentStatus::Stopped);
    let lost = recorded_connection::<u64>(false, None, AgentStatus::Ready);
    assert(ready == Connection::Stored(7u64) && paused == Connection::Stored(7u64) && changed is Refused && stopped is Refused && absent is Absent && lost is Refused); // checks restart_connection_rule with agent_restart_receipt_client::only_an_unchanged_open_agent_keeps_its_connection in restart_receipt::only_an_unchanged_open_agent_keeps_its_connection
}

fn a_runtime_is_known_by_all_its_parts(boot: &str) {
    let whole = retained_runtime(Some(3), Some(boot), Some(5u8));
    let unnumbered = retained_runtime(None, Some(boot), Some(5u8));
    let unstarted = retained_runtime(Some(3), None, Some(5u8));
    let detached = retained_runtime::<u8>(Some(3), Some(boot), None);
    assert(whole == Some((3u64, boot, 5u8)) && unnumbered is None && unstarted is None && detached is None); // checks restart_runtime_rule with agent_restart_receipt_client::a_runtime_is_known_by_all_its_parts in restart_receipt::a_runtime_is_known_by_all_its_parts
}

fn a_connection_resumes_the_present_conversation() {
    proof { reveal_strlit("first"); reveal_strlit("second"); }
    let same = resumes_conversation(Some("first"), Some("first"));
    let other = resumes_conversation(Some("first"), Some("second"));
    let unknown = resumes_conversation(None, None);
    let ended = resumes_conversation(Some("first"), None);
    assert(same && !other && !unknown && !ended); // checks restart_conversation_rule with agent_restart_receipt_client::a_connection_resumes_the_present_conversation in restart_receipt::a_connection_resumes_the_present_conversation
}

} // verus!
