//! Whether a conversation change may admit new input under its parent Sandbox.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mutation_admission_spec.rs");

/// The proofs that a change carries.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MutationProofs {
    pub settings: bool,
    pub execution: bool,
    pub trigger: bool,
    pub claim: bool,
    pub guard: bool,
}

/// The latest operation and the latest attempt at the first message.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputMarks {
    pub operation: Option<u64>,
    pub attempt: Option<(u32, u32)>,
}

/// The parent Sandbox, compared with the Agent and with the guard of the change.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdmittingParent {
    pub same_parent: bool,
    pub capturing: bool,
    pub unchanged: bool,
    pub active: bool,
    /// The parent is pausing, paused, reviving or rotating.
    pub transitional: bool,
}

/// Why the parent Sandbox does not admit the change.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParentRefusal {
    Conflict,
    CheckpointInProgress,
}

// Rule — A change carries at most one permission proof, only with new input and a parent guard. A settings proof excludes a command claim, and the other two need one.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures mutation_proofs_rule(proofs, admission, valid),
))]
pub fn valid_mutation_proofs(proofs: MutationProofs, admission: bool) -> bool {
    let command = proofs.execution || proofs.trigger;
    if !proofs.settings && !command {
        return true;
    }
    if (proofs.settings && command) || (proofs.execution && proofs.trigger) {
        return false;
    }
    admission && proofs.guard && proofs.claim == command
}

// Rule — A change admits input when it logs input, queues another message, starts another operation or starts another attempt at the first message.
#[cfg_attr(verus_keep_ghost, verus_spec(admits =>
    ensures input_admission_rule(logged, queued, before, after, admits),
))]
pub fn admits_new_input(logged: bool, queued: bool, before: InputMarks, after: InputMarks) -> bool {
    logged
        || queued
        || (after.operation.is_some() && after.operation != before.operation)
        || (after.attempt.is_some() && after.attempt != before.attempt)
}

// Rule — An unconfirmed interrupt retires only when its turn has ended in the same runtime generation, while the Agent is ready and nobody asked it to stop.
#[cfg_attr(verus_keep_ghost, verus_spec(retires =>
    ensures ended_interrupt_rule(unconfirmed, ready, stopping, active, generation, issued, retires),
))]
pub fn interrupt_outlived_turn(
    unconfirmed: bool,
    ready: bool,
    stopping: bool,
    active: Option<u64>,
    generation: Option<u64>,
    issued: u64,
) -> bool {
    unconfirmed && ready && !stopping && active.is_none() && generation == Some(issued)
}

// Rule — A guarded change needs new input or a queue recovery under the Agent's own unchanged parent, outside a checkpoint. A claimed command and a recovery need it active.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures parent_admission_rule(input, recovery, claimed, parent, admitted),
))]
pub fn admit_under_parent(
    input: bool,
    recovery: bool,
    claimed: bool,
    parent: AdmittingParent,
) -> Result<(), ParentRefusal> {
    let own = parent.same_parent && (input || recovery);
    if !own {
        return Err(ParentRefusal::Conflict);
    }
    if parent.capturing {
        return Err(ParentRefusal::CheckpointInProgress);
    }
    let usable = parent.active || (parent.transitional && !claimed && !recovery);
    if !usable || !parent.unchanged {
        return Err(ParentRefusal::Conflict);
    }
    Ok(())
}
