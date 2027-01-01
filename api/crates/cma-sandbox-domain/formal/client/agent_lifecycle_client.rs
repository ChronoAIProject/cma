use cma_sandbox_domain::agent::lifecycle::*;
use cma_sandbox_domain::agent_skill_status::AgentSkillInstallStatus;
use cma_sandbox_domain::agent_work::{AgentCleanupDebt, AgentWorkReceipt};
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::store::AgentStopReason;
use vstd::prelude::*;

verus! {

pub fn check_stop_request(reason: &AgentStopReason) {
    let admitted = stop_request_admitted(AgentStatus::Working, None, None);
    let requested = stop_request_admitted(AgentStatus::Working, Some(reason), None);
    let recorded = stop_request_admitted(AgentStatus::Working, None, Some(reason));
    let stopping = stop_request_admitted(AgentStatus::Stopping, None, None);
    assert(admitted is Ok && requested is Err && recorded is Err && stopping is Err); // checks stop_request_rule with agent_lifecycle_client::check_stop_request in agent_record::only_a_live_agent_accepts_its_first_stop
}

pub fn check_stopped_skill() {
    let pending = stop_fails_skill(AgentStatus::Stopping, Some(AgentSkillInstallStatus::Pending));
    let installed = stop_fails_skill(AgentStatus::Stopping, Some(AgentSkillInstallStatus::Installed));
    let live = stop_fails_skill(AgentStatus::Working, Some(AgentSkillInstallStatus::Pending));
    let none = stop_fails_skill(AgentStatus::Stopping, None);
    assert(pending && !installed && !live && !none); // checks stopped_skill_rule with agent_lifecycle_client::check_stopped_skill in agent_record::a_stop_fails_only_the_unconfirmed_last_skill
}

pub fn check_ended_turn(turn: u64) {
    let first = interrupted_turn(Some(turn));
    let second = interrupted_turn(first.active);
    assert(first.active is None && first.ended == Some(turn) && second.ended is None); // checks ended_turn_rule with agent_lifecycle_client::check_ended_turn in agent_record::an_interruption_ends_the_turn_once
}

pub fn check_open_process(receipts: &[AgentWorkReceipt], debts: &[AgentCleanupDebt], none: &[AgentWorkReceipt])
    requires
        receipts@.len() == 1, receipts@[0].effect is OpenConversation,
        debts@.len() == 1, debts@[0].effect is OpenConversation,
        none@.len() == 0,
{
    let uncertain = open_process_operation(none, debts);
    let twice = open_process_operation(receipts, debts);
    proof {
        assert(open_effect_at(none@, debts@, 0));
        assert(open_effect_at(receipts@, debts@, 0) && open_effect_at(receipts@, debts@, 1));
    }
    assert(uncertain is Ok && uncertain->Ok_0@ == debts@[0].operation_id@ && twice is Err); // checks open_process_rule with agent_lifecycle_client::check_open_process in agent_record::a_close_names_the_one_open_process
}

pub fn check_unset_counter() {
    let zero = counter_unset(&0);
    let one = counter_unset(&1);
    assert(zero && !one); // checks unset_counter_rule with agent_lifecycle_client::check_unset_counter in agent_record::a_counter_is_stored_once_it_counts
}

} // verus!
