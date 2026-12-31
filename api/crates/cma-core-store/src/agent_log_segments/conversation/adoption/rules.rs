//! Decide whether an original publication may take a legacy log into segments first.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — An adoption is only prepared where it is switched on, and never for a Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(asked => ensures adoption_request_rule(enabled, interrupts, asked)))]
pub fn adoption_asked(enabled: bool, interrupts: bool) -> bool {
    enabled && !interrupts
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

/// How a checkpoint compares with the publication that carries it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CarriedCheckpoint {
    pub same_agent: bool,
    pub same_entries: bool,
}

// Rule — A publication without a checkpoint is free. One with a checkpoint must be described by it.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures adoption_checkpoint_rule(checkpoint, fits)))]
pub fn checkpoint_fits(checkpoint: Option<CarriedCheckpoint>) -> bool {
    match checkpoint {
        Some(checkpoint) => checkpoint.same_agent && checkpoint.same_entries,
        None => true,
    }
}
