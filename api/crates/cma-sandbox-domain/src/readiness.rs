use crate::status::{AgentStatus, SandboxStatus};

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
            if matches!(facts.agent, AgentStatus::Paused)
                && matches!(facts.sandbox, SandboxStatus::Paused)
                && !startup_authority
            {
                return LineageReadiness::NeedsPreparation;
            }
            if matches!(facts.sandbox, SandboxStatus::Active)
                && interactive_followup
                && ((matches!(facts.agent, AgentStatus::Working) && facts.active_turn.is_some())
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReadbackIdentity<'a> {
    pub key: &'a str,
    pub target_turn: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReadbackState {
    pub valid: bool,
    pub same_receipt: bool,
    pub same_claim: bool,
    pub dispatched: bool,
    pub terminal: bool,
}

// Rule — A post-claim read may drive only the same valid and still unbound command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures matching_command_readback(&expected, &current, state, result)))]
pub fn dispatchable_readback(
    expected: ReadbackIdentity<'_>,
    current: ReadbackIdentity<'_>,
    state: ReadbackState,
) -> bool {
    state.valid
        && state.same_receipt
        && current.key == expected.key
        && equal_target_turn(current.target_turn, expected.target_turn)
        && state.same_claim
        && !state.dispatched
        && !state.terminal
}

// Rule — Retain exact target identity, including the absence of a target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == equal_readback_target(current, expected)))]
pub fn equal_target_turn(current: Option<u64>, expected: Option<u64>) -> bool {
    match (current, expected) {
        (Some(current), Some(expected)) => current == expected,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparationRoute {
    RefuseChannel,
    NoPreparation,
    RecheckStartup,
    AuthorizeRevival,
}

// Rule — Only an ordinary non-startup message needs fresh revival authorization.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preparation_route_rule(channel, first_message, message, startup, result)))]
pub fn preparation_route(
    channel: bool,
    first_message: bool,
    message: bool,
    startup: bool,
) -> PreparationRoute {
    if channel {
        PreparationRoute::RefuseChannel
    } else if first_message || !message {
        PreparationRoute::NoPreparation
    } else if startup {
        PreparationRoute::RecheckStartup
    } else {
        PreparationRoute::AuthorizeRevival
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettlementReadback {
    Corrupt,
    Terminal,
    ReconcileBound,
    SettleUnbound,
}

// Rule — Settle only an exact retained receipt; a durable binding permits reconciliation alone.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settlement_readback_rule(&expected, &current, same_receipt, terminal, bound, result)))]
pub fn settlement_readback(
    expected: ReadbackIdentity<'_>,
    current: ReadbackIdentity<'_>,
    same_receipt: bool,
    terminal: bool,
    bound: bool,
) -> SettlementReadback {
    if !same_receipt
        || current.key != expected.key
        || !equal_target_turn(current.target_turn, expected.target_turn)
    {
        SettlementReadback::Corrupt
    } else if terminal {
        SettlementReadback::Terminal
    } else if bound {
        SettlementReadback::ReconcileBound
    } else {
        SettlementReadback::SettleUnbound
    }
}
