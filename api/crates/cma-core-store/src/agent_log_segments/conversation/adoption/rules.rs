//! Decide whether an original publication may take a legacy log into segments first.

use crate::agent_log_segments::writer_gate::rules::cohort_contains;
use crate::compared::rules::{same_values, Compared};
use cma_conversation_types::sandbox::agent_operation::AgentOperationKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — An adoption is only prepared where it is switched on, and never for a publication with a Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(asked =>
    requires forall |i: int| 0 <= i < logs@.len() ==> one_operation(delivered, #[trigger] &logs@[i]),
    ensures adoption_request_rule(enabled, logs@, delivered, asked),
))]
pub fn adoption_asked<'a, T, D: Fn(&'a T) -> Option<AgentOperationKind>>(
    enabled: bool,
    logs: &'a [T],
    delivered: D,
) -> bool {
    if !enabled {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= logs@.len(),
            forall |i: int| 0 <= i < logs@.len() ==> one_operation(delivered, #[trigger] &logs@[i]),
            forall |i: int| 0 <= i < index ==> !delivers_stop(delivered, #[trigger] &logs@[i]),
        decreases logs@.len() - index
    ))]
    while index < logs.len() {
        if let Some(AgentOperationKind::Interrupt) = delivered(&logs[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — An operator names an Agent directly or through its owner.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures adoption_name_rule(agents@, owners@, agent, owner, named)))]
pub fn names_agent(agents: &[String], owners: &[String], agent: &str, owner: &str) -> bool {
    cohort_contains(agents, agent) || cohort_contains(owners, owner)
}

/// What the preflight has read so far. A missing answer was not asked yet.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AdoptionFacts {
    pub gate: bool,
    pub segmented: Option<bool>,
    /// The gate selects this Agent.
    pub selected: bool,
    /// The gate names this Agent or its owner.
    pub named: bool,
    pub valid: Option<bool>,
    /// The log comes near the end of a segment.
    pub pressed: Option<bool>,
    /// The same operation was admitted before.
    pub admitted: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdoptionStep {
    ReadAgent,
    /// Publish in the present format.
    Keep,
    Validate,
    /// Report why the publication itself is refused.
    Refuse,
    Measure,
    ReadAdmission,
    Adopt,
}

// Rule — A named Agent adopts at once, a selected one under pressure, and any other only to finish an admitted operation.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures adoption_step_rule(facts, step)))]
pub fn adoption_step(facts: AdoptionFacts) -> AdoptionStep {
    if !facts.gate {
        return AdoptionStep::Keep;
    }
    match facts.segmented {
        None => return AdoptionStep::ReadAgent,
        Some(true) => return AdoptionStep::Keep,
        Some(false) => {}
    }
    match facts.valid {
        None => return AdoptionStep::Validate,
        Some(false) if facts.selected => return AdoptionStep::Refuse,
        Some(false) => return AdoptionStep::Keep,
        Some(true) => {}
    }
    if facts.selected {
        if facts.named {
            return AdoptionStep::Adopt;
        }
        match facts.pressed {
            None => return AdoptionStep::Measure,
            Some(true) => return AdoptionStep::Adopt,
            Some(false) => {}
        }
    }
    match facts.admitted {
        None => AdoptionStep::ReadAdmission,
        Some(true) => AdoptionStep::Adopt,
        Some(false) => AdoptionStep::Keep,
    }
}

/// A checkpoint beside the publication that carries it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CarriedCheckpoint<'a, C, A, E, L, F> {
    pub agent: Compared<'a, C, A, E>,
    pub entries: Compared<'a, L, L, F>,
}

// Rule — A publication without a checkpoint is free. One with a checkpoint must be described by it.
#[cfg_attr(verus_keep_ghost, verus_spec(fits =>
    requires checkpoint matches Some(carried) ==> one_answer(carried.agent) && one_answer(carried.entries),
    ensures adoption_checkpoint_rule(checkpoint, fits),
))]
pub fn checkpoint_fits<'a, C, A, E, L, F>(
    checkpoint: Option<CarriedCheckpoint<'a, C, A, E, L, F>>,
) -> bool
where
    E: Fn(&'a C, &'a A) -> bool,
    F: Fn(&'a L, &'a L) -> bool,
{
    match checkpoint {
        Some(CarriedCheckpoint { agent, entries }) => same_values(agent) && same_values(entries),
        None => true,
    }
}
