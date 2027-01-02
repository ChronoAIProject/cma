use cma_core_store::agent_worker_transaction::sign_in::rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn a_request_or_a_finished_start_reads_the_sandbox() {
    let asked = reads_parent(true, AgentStatus::Working, AgentStatus::Working);
    let started = reads_parent(false, AgentStatus::Starting, AgentStatus::Ready);
    let starting = reads_parent(false, AgentStatus::Starting, AgentStatus::Starting);
    let resumed = reads_parent(false, AgentStatus::Paused, AgentStatus::Ready);
    assert(asked && started && !starting && !resumed); // checks sign_in_parent_rule with sign_in_client::a_request_or_a_finished_start_reads_the_sandbox in sign_in_publication::a_request_or_a_finished_start_reads_the_sandbox
}

fn only_a_request_writes_an_unchanged_sandbox() {
    let changed = written_parent(Some(8u64), 7u64, false);
    let asked_changed = written_parent(Some(8u64), 7u64, true);
    let asked = written_parent(None, 7u64, true);
    let quiet = written_parent(None, 7u64, false);
    assert(changed == Some(8u64) && asked_changed == Some(8u64) && asked == Some(7u64) && quiet is None); // checks sign_in_write_rule with sign_in_client::only_a_request_writes_an_unchanged_sandbox in sign_in_publication::a_finished_start_writes_only_a_changed_sandbox
}

fn only_the_sign_in_event_requests_sign_in() {
    let required = sign_in_requested(Some(SignInEvent::Required));
    let other = sign_in_requested(Some(SignInEvent::Other));
    let no_single_event = sign_in_requested(None);
    assert(required && !other && !no_single_event); // checks sign_in_event_rule with sign_in_client::only_the_sign_in_event_requests_sign_in in sign_in_publication::only_a_single_sign_in_event_is_a_request
}

fn sign_in_event_is_exact(event: Option<SignInEvent>) {
    let requested = sign_in_requested(event);
    assert(requested <==> (event matches Some(SignInEvent::Required)));
}

}
