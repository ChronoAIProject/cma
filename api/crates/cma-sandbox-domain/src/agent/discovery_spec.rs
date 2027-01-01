use crate::agent::lifecycle::idle_agent_rule;
use crate::agent_connection_rules::{reconnect_custody_rule, reconnect_incarnation_rule};
use crate::agent_setting_record::agent_settings_validation_rule;
use crate::lease::lease_facts;
use crate::status::agent_live;
use crate::SandboxModelError;

verus! {

pub open spec fn holdable_startup_rule(agent: StartingAgent<'_>, held: bool) -> bool {
    let f = lease_facts(agent.lease->0);
    held <==> {
        &&& agent.status is Starting && agent.stop is None && !agent.work_leased && agent.cleanup_debts == 0
        &&& agent.lease is Some && f.1 is StartAgent && f.2 == agent.fence && f.7 is Executing && f.4 == "unclaimed"@
    }
}

pub open spec fn startup_scope_rule(scope: StartupScope<'_>, agent: StartingAgent<'_>, included: bool) -> bool {
    match scope {
        StartupScope::All => included,
        StartupScope::Exclude(listed) => included <==> !listed || !holdable_startup_rule(agent, true),
        StartupScope::Probe { wanted, actual } => included <==> wanted@ == actual@ && holdable_startup_rule(agent, true),
    }
}

pub open spec fn pending_kind(status: AgentStatus, stop: Option<&AgentStopReason>) -> Option<MajorOpKind> {
    match status {
        AgentStatus::Starting => if stop is None { Some(MajorOpKind::StartAgent) } else { None },
        AgentStatus::Stopping => Some(MajorOpKind::StopAgent),
        AgentStatus::Restarting => Some(MajorOpKind::RestartAgent),
        AgentStatus::Deleting => Some(MajorOpKind::DeleteAgent),
        _ => None,
    }
}

pub open spec fn pending_operation_rule(status: AgentStatus, stop: Option<&AgentStopReason>, kind: Option<MajorOpKind>) -> bool {
    kind == pending_kind(status, stop)
}

pub open spec fn message_open(state: Option<FirstMessageDelivery>) -> bool {
    state is Some && !(state->0 is Completed) && !(state->0 is Failed)
}

pub open spec fn pending_tasks_rule(agent: WaitingAgent<'_>, tasks: Option<PendingTasks>) -> bool {
    let kind = pending_kind(agent.status, agent.stop);
    let f = lease_facts(agent.lease->0);
    let operation = agent.lease is Some && kind == Some(f.1) && f.2 == agent.fence;
    let background = agent.status is Ready && agent.stop is None;
    let skill = background && agent.skill_admitted;
    let message = background && message_open(agent.first_message);
    if agent.status is Starting && agent.stop is None || operation || skill || message {
        tasks == Some(PendingTasks { operation, skill, first_message: message, controlled: kind is Some })
    } else {
        tasks is None
    }
}

pub open spec fn connection_plan_rule(agent: ConnectedAgent<'_>, plan: Option<ConnectionPlan<'_>>) -> bool {
    let state = if agent.operation is Some { Some((agent.operation->0).1) } else { None };
    let held = state is Some && (state->0 is DispatchFenced || state->0 is RecoveryRequired);
    &&& plan is None <==> !agent_live(agent.status, true) || reconnect_incarnation_rule(agent.conversation, agent.generation, None)
    &&& plan is Some ==> {
        &&& reconnect_incarnation_rule(agent.conversation, agent.generation, Some((plan->0.conversation, plan->0.generation)))
        &&& reconnect_custody_rule(agent.status, agent.stop, agent.lease, agent.fence, plan->0.recoverable)
        &&& plan->0.active_work <==> !(agent.status is Ready) || agent.active_turn is Some || held || message_open(agent.first_message)
        &&& plan->0.takes_context <==> {
            &&& idle_agent_rule(agent.status, agent.settled, agent.stop, agent.active_turn, agent.queued@, agent.first_message, state, true)
            &&& agent_settings_validation_rule(agent.settings, Ok::<(), SandboxModelError>(()))
        }
    }
}

} // verus!
