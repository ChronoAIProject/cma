use cma_core_store::{agent_restart_predecessor::rules::StopEvidence, agent_stop_evidence::rules::*, sandbox_transactions::stop_settlement::StopEffect};
use cma_sandbox_domain::{lease::{LeaseObservation, MajorOpKind}, status::AgentStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn a_reply_names_its_slot_fence_and_runtime(id: &str, other: &str)
    requires id@ != other@, id@.len() > 0,
{
    let agent = StoppedAgent { agent: id, worktree: id, workspace: id, sandbox: id, status: AgentStatus::Stopping, reason: None, requested: None, stopped_at: None, revision: 7, conversation: Some(id), trimmed: Some(id), operation: None, fence: 6 };
    let lease = LeaseObservation { id, kind: MajorOpKind::StopAgent, fence: 6, owner: id, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 5 };
    let effect = StopEffect { sandbox: id, workspace: Some(id), origin_fence: 5, authority_fence: 6, effect: id, slot: id, live_processes: 0 };
    let reply = StopReply { effect, generation: 2, boot: id, home: id };
    let time = StopTime { text: other, seconds: Some(9) };
    let exact = reply_evidence(&agent, &lease, id, &Some(reply), time);
    let running = reply_evidence(&agent, &lease, id, &Some(StopReply { effect: StopEffect { live_processes: 1, ..effect }, ..reply }), time);
    let earlier = reply_evidence(&agent, &lease, id, &Some(StopReply { effect: StopEffect { authority_fence: 5, ..effect }, ..reply }), time);
    let nameless = reply_evidence(&agent, &lease, id, &Some(StopReply { generation: 0, ..reply }), time);
    let unreadable = reply_evidence(&agent, &lease, id, &Some(reply), StopTime { seconds: None, ..time });
    let missing = reply_evidence(&agent, &lease, id, &None, time);
    assert(exact is Some && exact->0.completed@ == other@ && exact->0.generation == 2 && exact->0.fence == 5 && running is None && earlier is None && nameless is None && unreadable is None && missing is None); // checks reply_evidence_rule with stop_evidence_client::a_reply_names_its_slot_fence_and_runtime in stop_evidence::an_owner_stop_is_read_back_from_its_own_reply
}

fn only_an_executing_stop_is_acknowledged(id: &str, blank: &str)
    requires id@.len() > 0, blank@.len() == 0,
{
    let agent = StoppedAgent { agent: id, worktree: id, workspace: id, sandbox: id, status: AgentStatus::Stopping, reason: None, requested: None, stopped_at: None, revision: 7, conversation: Some(id), trimmed: Some(id), operation: None, fence: 6 };
    let lease = LeaseObservation { id, kind: MajorOpKind::StopAgent, fence: 6, owner: id, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 5 };
    let effect = StopEffect { sandbox: id, workspace: Some(id), origin_fence: 5, authority_fence: 6, effect: id, slot: id, live_processes: 0 };
    let reply = Some(StopReply { effect, generation: 2, boot: id, home: id });
    let time = StopTime { text: id, seconds: Some(9) };
    let exact = owner_stop(&agent, &lease, id, &reply, time);
    let restart = owner_stop(&agent, &LeaseObservation { kind: MajorOpKind::RestartAgent, ..lease }, id, &reply, time);
    let ended = owner_stop(&agent, &LeaseObservation { phase: OpExecPhase::FencingRollback, ..lease }, id, &reply, time);
    let silent = owner_stop(&StoppedAgent { trimmed: Some(blank), ..agent }, &lease, id, &reply, time);
    assert(exact is Some && restart is None && ended is None && silent is None); // checks owner_stop_rule with stop_evidence_client::only_an_executing_stop_is_acknowledged in stop_evidence::an_owner_stop_is_read_back_from_its_own_reply
}

fn an_acknowledgement_is_proved_again(id: &str, other: &str)
    requires id@ != other@, other@ != "owner"@,
{
    let agent = StoppedAgent { agent: id, worktree: id, workspace: id, sandbox: id, status: AgentStatus::Stopped, reason: Some("owner"), requested: None, stopped_at: Some(id), revision: 7, conversation: Some(id), trimmed: Some(id), operation: None, fence: 6 };
    let evidence = StopEvidence { agent: id, workspace: id, sandbox: id, generation: 2, home: id, boot: id, operation: id, fence: 5, completed: id, completed_at: Some(9) };
    let stored = StoredStop { evidence, worktree: id, conversation: id };
    let exact = stop_acknowledged(&agent, &stored, &Some(evidence));
    let unproved = stop_acknowledged(&agent, &stored, &None);
    let rebooted = stop_acknowledged(&agent, &stored, &Some(StopEvidence { boot: other, ..evidence }));
    let retimed = stop_acknowledged(&StoppedAgent { stopped_at: Some(other), ..agent }, &stored, &Some(evidence));
    let stopping = stop_acknowledged(&StoppedAgent { status: AgentStatus::Stopping, stopped_at: None, ..agent }, &stored, &Some(evidence));
    let forced = stop_acknowledged(&StoppedAgent { requested: Some(other), ..agent }, &stored, &Some(evidence));
    let moved = stop_acknowledged(&agent, &StoredStop { worktree: other, ..stored }, &Some(evidence));
    assert(exact && !unproved && !rebooted && !retimed && stopping && !forced && !moved); // checks stop_acknowledged_rule with stop_evidence_client::an_acknowledgement_is_proved_again in stop_evidence::an_owner_stop_is_read_back_from_its_own_reply
}

fn a_rollback_takes_the_next_fence(id: &str, other: &str)
    requires id@ != other@, id@.len() > 0,
{
    let lease = LeaseObservation { id, kind: MajorOpKind::RestartAgent, fence: 6, owner: id, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::FencingRollback, origin: 4 };
    let reservation = RollbackReservation { operation: id, origin: 4, write: 5, authority: 6, effect: id };
    let exact = rollback_reserved(&reservation, &lease, id);
    let skipped = rollback_reserved(&RollbackReservation { write: 4, ..reservation }, &lease, id);
    let foreign = rollback_reserved(&RollbackReservation { operation: other, ..reservation }, &lease, id);
    let sent = rollback_reserved(&RollbackReservation { effect: other, ..reservation }, &lease, id);
    let executing = rollback_reserved(&reservation, &LeaseObservation { phase: OpExecPhase::Executing, ..lease }, id);
    assert(exact && !skipped && !foreign && !sent && !executing); // checks rollback_reserved_rule with stop_evidence_client::a_rollback_takes_the_next_fence in stop_evidence::a_stopped_restart_proves_its_stop_once
}

fn a_resting_agent_has_no_request(id: &str, other: &str, blank: &str)
    requires id@ != other@, id@.len() > 0, blank@.len() == 0, other@ != "owner"@,
{
    let agent = StoppedAgent { agent: id, worktree: id, workspace: id, sandbox: id, status: AgentStatus::Stopped, reason: Some("owner"), requested: None, stopped_at: Some(id), revision: 7, conversation: Some(id), trimmed: Some(id), operation: None, fence: 6 };
    let conversation = KeptConversation { text: id, trimmed: id };
    let time = StopTime { text: id, seconds: Some(9) };
    let exact = owner_rest(&agent, &conversation, time);
    let asked = owner_rest(&StoppedAgent { requested: Some(id), ..agent }, &conversation, time);
    let held = owner_rest(&StoppedAgent { operation: Some(id), ..agent }, &conversation, time);
    let failed = owner_rest(&StoppedAgent { reason: Some(other), ..agent }, &conversation, time);
    let silent = owner_rest(&agent, &KeptConversation { trimmed: blank, ..conversation }, time);
    let retimed = owner_rest(&agent, &conversation, StopTime { text: other, ..time });
    assert(exact && !asked && !held && !failed && !silent && !retimed); // checks owner_rest_rule with stop_evidence_client::a_resting_agent_has_no_request in stop_evidence::a_stopped_restart_proves_its_stop_once
}

fn a_stopped_restart_must_be_settled(id: &str, other: &str)
    requires id@ != other@, id@.len() > 0,
{
    let agent = StoppedAgent { agent: id, worktree: id, workspace: id, sandbox: id, status: AgentStatus::Stopped, reason: Some("owner"), requested: None, stopped_at: Some(id), revision: 7, conversation: Some(id), trimmed: Some(id), operation: None, fence: 6 };
    let lease = LeaseObservation { id, kind: MajorOpKind::RestartAgent, fence: 6, owner: id, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::FencingRollback, origin: 4 };
    let reservation = RollbackReservation { operation: id, origin: 4, write: 5, authority: 6, effect: id };
    let settled = SettledRestart { operation: id, fence: 6, revision: 7 };
    let conversation = KeptConversation { text: id, trimmed: id };
    let effect = StopEffect { sandbox: id, workspace: Some(id), origin_fence: 4, authority_fence: 6, effect: id, slot: id, live_processes: 0 };
    let reply = Some(StopReply { effect, generation: 2, boot: id, home: id });
    let time = StopTime { text: id, seconds: Some(9) };
    let exact = rollback_stop(&agent, &lease, id, &reservation, &settled, &conversation, &reply, time);
    let later = rollback_stop(&agent, &lease, id, &reservation, &SettledRestart { revision: 8, ..settled }, &conversation, &reply, time);
    let foreign = rollback_stop(&agent, &lease, id, &reservation, &SettledRestart { operation: other, ..settled }, &conversation, &reply, time);
    let moved = rollback_stop(&StoppedAgent { fence: 7, ..agent }, &lease, id, &reservation, &settled, &conversation, &reply, time);
    let silent = rollback_stop(&agent, &lease, id, &reservation, &settled, &conversation, &None, time);
    assert(exact is Some && exact->0.fence == 4 && later is None && foreign is None && moved is None && silent is None); // checks rollback_stop_rule with stop_evidence_client::a_stopped_restart_must_be_settled in stop_evidence::a_stopped_restart_proves_its_stop_once
}

fn an_acknowledgement_comes_first() {
    let stored = stop_source(Some(3u64), |value: u64| -> (r: u64) ensures r == value { value }, || -> (r: u64) ensures r == 9 { 9 });
    let rolled = stop_source(None, |value: u64| -> (r: u64) ensures r == value { value }, || -> (r: u64) ensures r == 9 { 9 });
    assert(stored == 3 && rolled == 9); // checks stop_source_rule with stop_evidence_client::an_acknowledgement_comes_first in stop_evidence::an_acknowledgement_hides_the_stopped_restart
}

fn a_missing_value_gives_its_error() {
    let kept = required_value(Some(7u64), 3u8);
    let missing = required_value::<u64, u8>(None, 3u8);
    assert(kept == Ok::<u64, u8>(7u64) && missing == Err::<u64, u8>(3u8)); // checks required_value_rule with stop_evidence_client::a_missing_value_gives_its_error in stop_evidence::a_stopped_restart_proves_its_stop_once
}

}
