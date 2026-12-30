//! Persisted stages of an Agent access request.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("phase_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentAccessPhase {
    Pending,
    Connecting,
    WaitingQuiet,
    Updating,
    Pausing,
    Granting,
    Reviving,
    Notifying,
    Succeeded,
    Denied,
    Failed,
}
impl AgentAccessPhase {
    // Rule — Succeeded, denied and failed requests have no further execution stage.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures phase_terminal(self, result)))]
    pub fn terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Denied | Self::Failed)
    }
    // Rule — Only in-progress execution stages after connection are applying.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures phase_applying(self, result)))]
    pub fn applying(self) -> bool {
        matches!(
            self,
            Self::WaitingQuiet
                | Self::Updating
                | Self::Pausing
                | Self::Granting
                | Self::Reviving
                | Self::Notifying
        )
    }

    /// A connection lookup remains available from approval through active execution.
    #[cfg_attr(verus_keep_ghost, verus_spec(visible => ensures connection_services_visible(self, visible)))]
    pub fn allows_connection_service_read(self) -> bool {
        matches!(self, Self::Connecting) || self.applying()
    }

    // Rule — Select the exact public status supplied for this persisted phase.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures phase_status(self, statuses, result)))]
    pub fn select_status<T: Copy>(self, statuses: [T; 6]) -> T {
        match self {
            Self::Pending => statuses[0],
            Self::Connecting => statuses[1],
            Self::Succeeded => statuses[3],
            Self::Denied => statuses[4],
            Self::Failed => statuses[5],
            _ => statuses[2],
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DecisionKind {
    None,
    Approved,
    Denied,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PhaseEvidence {
    pub hot_update: bool,
    pub pause: bool,
    pub grant: bool,
    pub revive: bool,
    pub credential: bool,
    pub runtime: bool,
    pub notification: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures decision_fits_phase(phase, decision, approval_time, valid)))]
pub fn decision_is_valid(
    phase: AgentAccessPhase,
    decision: DecisionKind,
    approval_time: bool,
) -> bool {
    let approved = matches!(decision, DecisionKind::Approved);
    approval_time == approved
        && match phase {
            AgentAccessPhase::Pending => matches!(decision, DecisionKind::None),
            AgentAccessPhase::Denied => matches!(decision, DecisionKind::Denied),
            AgentAccessPhase::Failed => true,
            _ => approved,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures evidence_fits_phase(phase, evidence, valid)))]
pub fn evidence_is_valid(phase: AgentAccessPhase, evidence: PhaseEvidence) -> bool {
    use AgentAccessPhase::*;

    let delivering = matches!(phase, Notifying | Succeeded);
    (!matches!(phase, Pausing | Granting | Reviving | Notifying | Succeeded)
        || evidence.hot_update
        || evidence.pause)
        && (!matches!(phase, Updating | Reviving | Notifying | Succeeded) || evidence.grant)
        && (!delivering || (evidence.credential && evidence.runtime))
        && (!delivering || evidence.hot_update || evidence.revive)
        && (!matches!(phase, Succeeded) || evidence.notification)
}

/// Older records used the runtime's generation for the delivered conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivered_generation_matches(stored, legacy, result)))]
pub fn delivered_generation(stored: Option<u64>, legacy: Option<u64>) -> Option<u64> {
    match stored {
        Some(_) => stored,
        None => legacy,
    }
}

/// A retained notification can refer only to a storable revision and turn.
/// One previous command may be recorded per completed attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures notification_history_fits(attempt, revision, turn, history, valid)))]
pub fn notification_history_is_valid(
    attempt: u32,
    revision: u64,
    turn: Option<u64>,
    history: usize,
) -> bool {
    if revision == 0 || revision > i64::MAX as u64 || attempt > 64 {
        return false;
    }
    match turn {
        Some(turn) if turn == 0 || turn > i64::MAX as u64 => false,
        _ => history <= attempt as usize,
    }
}

/// A stored worker lease must name the exact request, token and holder.
/// A terminal request must not retain any worker lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LeaseObservation<'a> {
    pub request_id: &'a str,
    pub token: &'a str,
    pub holder: &'a str,
    pub expires_at: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures record_lease_fits(id, phase, lease, valid)))]
pub fn record_lease_is_valid(
    id: &str,
    phase: AgentAccessPhase,
    lease: Option<LeaseObservation<'_>>,
) -> bool {
    match lease {
        None => true,
        Some(lease) => {
            !phase.terminal()
                && lease.request_id == id
                && !lease.token.is_empty()
                && !lease.holder.is_empty()
                && lease.expires_at > 0
        }
    }
}
