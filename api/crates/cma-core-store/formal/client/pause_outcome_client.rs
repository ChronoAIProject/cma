use cma_core_store::sandbox_transactions::pause_outcome_rules::{
    agent_returns, one_late, pause_cancelled_rule, pause_ends, pause_is_cancelled, wakes_commands,
};
use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn only_an_executing_pause_of_the_sandbox_ends(sandbox: &OperationResource, agent: &OperationResource)
        requires sandbox is Sandbox, agent is Agent,
    {
        let own = pause_ends(sandbox, MajorOpKind::PauseSandbox, OpExecPhase::Executing);
        let child = pause_ends(agent, MajorOpKind::PauseSandbox, OpExecPhase::Executing);
        let revive = pause_ends(sandbox, MajorOpKind::ReviveSandbox, OpExecPhase::Executing);
        let back = pause_ends(sandbox, MajorOpKind::PauseSandbox, OpExecPhase::FencingRollback);
        assert(own && !child && !revive && !back); // checks pause_ends_rule with pause_outcome_client::only_an_executing_pause_of_the_sandbox_ends in pause_outcome::a_foreign_operation_ends_no_pause
    }

    pub fn only_a_proved_pause_is_cancelled<P: Copy + FnOnce() -> bool, F: FnOnce() -> bool>(sandbox: &OperationResource, agent: &OperationResource, own: P, foreign: F)
        requires
            sandbox is Sandbox, agent is Agent, own.requires(()), one_late(own), own.ensures((), true),
            foreign.requires(()), one_late(foreign), foreign.ensures((), false),
    {
        let unread = || -> (proved: bool) requires false, { true };
        let proved = pause_is_cancelled(sandbox, MajorOpKind::PauseSandbox, own);
        let other = pause_is_cancelled(sandbox, MajorOpKind::PauseSandbox, foreign);
        let child = pause_is_cancelled(agent, MajorOpKind::PauseSandbox, unread);
        let revive = pause_is_cancelled(sandbox, MajorOpKind::ReviveSandbox, unread);
        assert(proved && !other && !child && !revive); // checks pause_cancelled_rule with pause_outcome_client::only_a_proved_pause_is_cancelled in pause_outcome::a_foreign_operation_ends_no_pause
    }

    pub fn only_an_idle_parked_agent_returns() {
        let own = agent_returns(AgentStatus::Paused, Some(7), 7, None::<u8>, None::<u8>);
        let ready = agent_returns(AgentStatus::Ready, Some(7), 7, None::<u8>, None::<u8>);
        let older = agent_returns(AgentStatus::Paused, Some(6), 7, None::<u8>, None::<u8>);
        let unbound = agent_returns(AgentStatus::Paused, None, 7, None::<u8>, None::<u8>);
        let working = agent_returns(AgentStatus::Paused, Some(7), 7, Some(1u8), None::<u8>);
        let late = agent_returns(AgentStatus::Paused, Some(7), 7, None::<u8>, Some(1u8));
        assert(own && !ready && !older && !unbound && !working && !late); // checks returned_agent_rule with pause_outcome_client::only_an_idle_parked_agent_returns in pause_outcome::a_cancelled_pause_gives_back_only_its_parked_agents
    }

    pub fn only_a_released_command_wakes_its_worker() {
        let one = wakes_commands(1);
        let none = wakes_commands(0);
        assert(one && !none); // checks command_wake_rule with pause_outcome_client::only_a_released_command_wakes_its_worker in pause_outcome::only_a_released_command_wakes_its_worker
    }

    /// The same inputs have one answer.
    proof fn pause_is_cancelled_has_one_answer<Call2: FnOnce() -> bool>(
        resource: &OperationResource, kind: MajorOpKind, proved: Call2, one: bool, other: bool,
    )
        requires
            resource is Sandbox && kind is PauseSandbox ==> proved.requires(()) && one_late(proved),
            pause_cancelled_rule(resource, kind, proved, one),
            pause_cancelled_rule(resource, kind, proved, other),
        ensures
            one == other,
    {
    }
}
