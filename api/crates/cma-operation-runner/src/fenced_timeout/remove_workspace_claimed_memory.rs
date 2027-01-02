//! Decisions over the locked Workspace removal roster.

use crate::fenced_timeout::workspace_removal_terminal::MemoryRemovalRoster;
use crate::removal::{RemovalChildScope, removal_child_belongs};
use cma_sandbox_domain::admission::{
    AdmissionDecision, AdmissionRequest, AdmissionState, classify_request,
};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("remove_workspace_claimed_memory_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovalEvidenceMode {
    ValidateDeleted,
    ConfirmTerminal,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovalEvidenceRead {
    Corrupt,
    Drift,
    DeletedAgents,
    AllVictims,
}

/// Rule — Refuse the original roster error before choosing which victim evidence to read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_evidence_read_result(roster, mode, result)))]
pub fn removal_evidence_read(
    roster: MemoryRemovalRoster,
    mode: RemovalEvidenceMode,
) -> RemovalEvidenceRead {
    match roster {
        MemoryRemovalRoster::Corrupt => RemovalEvidenceRead::Corrupt,
        MemoryRemovalRoster::Conflict => RemovalEvidenceRead::Drift,
        MemoryRemovalRoster::Matched => match mode {
            RemovalEvidenceMode::ValidateDeleted => RemovalEvidenceRead::DeletedAgents,
            RemovalEvidenceMode::ConfirmTerminal => RemovalEvidenceRead::AllVictims,
        },
    }
}

/// Rule — The terminal-only facade accepts exactly successful complete evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(terminal => ensures removal_terminal_answer_result(evidence, terminal)))]
pub fn removal_terminal_answer<E>(evidence: Result<bool, E>) -> bool {
    matches!(evidence, Ok(true))
}

/// Rule — Only records for the exact Workspace contribute to the observed roster.
#[cfg_attr(verus_keep_ghost, verus_spec(member => ensures removal_roster_member_result(workspace, row_workspace, member)))]
pub fn removal_roster_member(workspace: &str, row_workspace: &str) -> bool {
    workspace == row_workspace
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveRemovalChildAction {
    Conflict,
    Skip,
    Stop,
    Delete,
}

/// Rule — Check scope first, then authorize exactly the original Stop or Delete under an Active parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_removal_child_result(workspace, child, status, result)))]
pub fn active_removal_child_action(
    workspace: RemovalChildScope<'_>,
    child: RemovalChildScope<'_>,
    status: AgentStatus,
) -> ActiveRemovalChildAction {
    use ActiveRemovalChildAction::{Conflict, Delete, Skip, Stop};
    use AdmissionDecision::{Admit, Preempt};

    if !removal_child_belongs(workspace, child) {
        return Conflict;
    }
    let parent = AdmissionState {
        sandbox: SandboxStatus::Active,
        in_flight_update_target: None,
        has_working_agent: false,
    };
    match status {
        AgentStatus::Paused => Stop,
        AgentStatus::Stopped | AgentStatus::Failed => {
            match classify_request(parent, AdmissionRequest::DeleteAgent(status)) {
                Admit | Preempt => Delete,
                _ => Skip,
            }
        }
        AgentStatus::Starting
        | AgentStatus::Ready
        | AgentStatus::Working
        | AgentStatus::WaitingApproval => {
            match classify_request(parent, AdmissionRequest::StopAgent(status)) {
                Admit | Preempt => Stop,
                _ => Skip,
            }
        }
        AgentStatus::Stopping
        | AgentStatus::Restarting
        | AgentStatus::Deleting
        | AgentStatus::Deleted => Skip,
    }
}
