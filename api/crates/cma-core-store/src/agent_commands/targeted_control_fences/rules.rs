#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Use the least retained floor, ignoring an absent observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures targeted_floor_rule(text, presentation, result)))]
pub fn earliest_floor(text: Option<u64>, presentation: Option<u64>) -> Option<u64> {
    match (text, presentation) {
        (Some(text), Some(presentation)) if text <= presentation => Some(text),
        (Some(_), Some(presentation)) => Some(presentation),
        (text, None) => text,
        (None, presentation) => presentation,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RevisionMode {
    PublicCancel,
    PairedInterrupt,
    Exact,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct OutputFence {
    pub observed_advance: bool,
    pub fresh_floor: Option<u64>,
    pub has_presentation: bool,
}

// Rule — An advance needs retained evidence below the current revision. Each policy keeps its own fresh floor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures targeted_output_fence_rule(mode, text, presentation, observed, current, result)))]
pub fn output_fence(
    mode: RevisionMode,
    text: Option<u64>,
    presentation: Option<u64>,
    observed: u64,
    current: u64,
) -> OutputFence {
    let minimum = earliest_floor(text, presentation);
    let observed_advance =
        matches!(minimum, Some(floor) if floor <= observed && observed < current);
    let fresh_floor = match mode {
        RevisionMode::PublicCancel => minimum,
        RevisionMode::PairedInterrupt => presentation,
        RevisionMode::Exact => None,
    };
    OutputFence {
        observed_advance,
        fresh_floor,
        has_presentation: presentation.is_some(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ResponseFenceField {
    Absent,
    Integer(i64),
    Invalid,
}

// Rule — Initialize an absent response fence, or advance a positive existing signed fence by one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures targeted_response_fence_rule(field, result)))]
pub fn next_response_fence(field: ResponseFenceField) -> Option<u64> {
    let previous = match field {
        ResponseFenceField::Absent => 0,
        ResponseFenceField::Integer(value) if value > 0 => value,
        _ => return None,
    };
    let next = previous.checked_add(1)?;
    Some(next as u64)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ResourceFence<Agent, Parent> {
    Agent(Agent),
    Sandbox(Parent),
}

// Rule — Fence the supplied Agent before the supplied parent Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures targeted_write_order_rule(agent, parent, result)))]
pub fn resource_order<Agent, Parent>(
    agent: Agent,
    parent: Parent,
) -> [ResourceFence<Agent, Parent>; 2] {
    [ResourceFence::Agent(agent), ResourceFence::Sandbox(parent)]
}
