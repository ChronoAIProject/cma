use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("readiness_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineageReadiness {
    Eligible,
    Unavailable,
    NeedsPreparation,
    WaitingForActiveTurn,
    TargetTurnChanged,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CommandTarget {
    Message {
        startup_authority: bool,
        interactive_followup: bool,
    },
    Control {
        target_turn: Option<u64>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LineageFacts {
    pub agent: AgentStatus,
    pub sandbox: SandboxStatus,
    pub stop_requested: bool,
    pub command_order: u64,
    pub pre_restart_order: Option<u64>,
    pub active_turn: Option<u64>,
    pub unsettled_first_message: bool,
    pub command: CommandTarget,
}

// Rule — Select the next action from retained lifecycle, command order and exact turn evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lineage_readiness_rule(&facts, result)))]
pub fn lineage_readiness(facts: LineageFacts) -> LineageReadiness {
    let predates_restart = match facts.pre_restart_order {
        Some(order) => facts.command_order <= order,
        None => false,
    };
    if !facts.agent.is_live()
        || predates_restart
        || facts.stop_requested
        || matches!(
            facts.sandbox,
            SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired
        )
    {
        return LineageReadiness::Unavailable;
    }
    match facts.command {
        CommandTarget::Message {
            startup_authority,
            interactive_followup,
        } => {
            if facts.agent == AgentStatus::Paused
                && facts.sandbox == SandboxStatus::Paused
                && !startup_authority
            {
                return LineageReadiness::NeedsPreparation;
            }
            if facts.sandbox == SandboxStatus::Active
                && interactive_followup
                && ((facts.agent == AgentStatus::Working && facts.active_turn.is_some())
                    || (matches!(
                        facts.agent,
                        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
                    ) && facts.unsettled_first_message))
            {
                return LineageReadiness::WaitingForActiveTurn;
            }
        }
        CommandTarget::Control { target_turn } => {
            if !control_target_is_current(target_turn, facts.active_turn) {
                return LineageReadiness::TargetTurnChanged;
            }
        }
    }
    LineageReadiness::Eligible
}

// Rule — A control can address only the exact active turn, and absence never establishes authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == current_control_target(target, current)))]
pub fn control_target_is_current(target: Option<u64>, current: Option<u64>) -> bool {
    match (target, current) {
        (Some(target), Some(current)) => target == current,
        _ => false,
    }
}
