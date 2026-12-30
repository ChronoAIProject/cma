#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandEvidence {
    pub interrupt: bool,
    pub person_owner: bool,
    pub event_cursor: u64,
    pub turn: u64,
    pub operation: u64,
}

// Rule — Only the owning person's interrupt within its turn interval can retire.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ended_interrupt_command_rule(evidence, result)))]
pub fn accepts_current_command(evidence: CommandEvidence) -> bool {
    evidence.interrupt
        && evidence.person_owner
        && evidence.event_cursor >= evidence.turn
        && evidence.event_cursor < evidence.operation
}

// Rule — A blocked command can resume this settlement only after the Stop target has changed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ended_interrupt_recheck_rule(blocked, changed_turn, result)))]
pub fn accepts_recheck(blocked: bool, changed_turn: bool) -> bool {
    !blocked || changed_turn
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditEvidence {
    pub dispatch: bool,
    pub agent: bool,
    pub owner: bool,
    pub actor: bool,
    pub source: bool,
    pub credential: bool,
    pub audit_revision: u64,
    pub command_revision: u64,
    pub command_kind: bool,
    pub sandbox: bool,
}

// Rule — The guarded dispatch audit must identify the same command authority and no future revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ended_interrupt_audit_rule(evidence, result)))]
pub fn accepts_audit(evidence: AuditEvidence) -> bool {
    evidence.dispatch
        && evidence.agent
        && evidence.owner
        && evidence.actor
        && evidence.source
        && evidence.credential
        && evidence.audit_revision <= evidence.command_revision
        && evidence.command_kind
        && evidence.sandbox
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetEvidence {
    pub same_agent: bool,
    pub terminal_agrees: bool,
    pub dispatch: Option<(u64, u64)>,
    pub generation: u64,
    pub operation: u64,
}

// Rule — A completion may retire only its own Agent incarnation's earlier dispatched response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ended_interrupt_target_rule(evidence, result)))]
pub fn accepts_target_response(evidence: TargetEvidence) -> bool {
    evidence.same_agent
        && evidence.terminal_agrees
        && matches!(evidence.dispatch, Some((generation, sequence))
            if generation == evidence.generation && sequence < evidence.operation)
}

// Rule — Publish exactly one successor command revision, or stop at the representation limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ended_interrupt_revision_rule(revision, result)))]
pub fn next_revision(revision: u64) -> Option<u64> {
    revision.checked_add(1)
}
