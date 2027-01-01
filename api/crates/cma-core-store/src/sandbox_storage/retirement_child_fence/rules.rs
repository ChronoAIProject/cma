//! Parent write acknowledgement and the fallback observation for a child obligation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FenceObservation {
    WriteMatched(u64),
    ParentPresent(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FenceStep {
    Allow,
    ReadParent,
    Refuse,
}

/// A single fenced write permits publication. Any other count requires a parent read.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures child_fence_step_rule(observation, step)))]
pub fn child_fence_step(observation: FenceObservation) -> FenceStep {
    match observation {
        FenceObservation::WriteMatched(1) | FenceObservation::ParentPresent(false) => {
            FenceStep::Allow
        }
        FenceObservation::WriteMatched(_) => FenceStep::ReadParent,
        FenceObservation::ParentPresent(true) => FenceStep::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ACTION_FIELD: &str = "native_retirement_action_v1";

#[cfg_attr(verus_keep_ghost, verus_verify)]
const CHILD_WRITE_FENCE: &str = "native_retirement_writer_fence";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChildFenceQuery<'a> {
    pub parent: (&'static str, &'a str),
    pub schema: (&'static str, i64),
    pub action: &'static str,
    pub seal: &'static str,
    pub exists: (&'static str, bool),
    pub status: (&'static str, &'static str, [&'static str; 2]),
    pub update: (&'static str, &'static str, i64),
    pub projection: (&'static str, i32),
}

/// Guard the same parent against both retirement markers and retiring or retired status.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures child_fence_query_rule(parent, schema, plan)))]
pub fn child_fence_query(parent: &str, schema: i64) -> ChildFenceQuery<'_> {
    ChildFenceQuery {
        parent: ("_id", parent),
        schema: ("document_schema_version", schema),
        action: ACTION_FIELD,
        seal: "retirement_seal",
        exists: ("$exists", false),
        status: ("status", "$nin", ["retiring", "retired"]),
        update: ("$inc", CHILD_WRITE_FENCE, 1),
        projection: ("_id", 1),
    }
}

/// Preserve a write error, confirm a single match, or require the parent read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_fence_write_result_rule(observed, result)))]
pub fn child_fence_write_result<E>(observed: Result<u64, E>) -> Result<bool, E> {
    let matched = observed?;
    Ok(matches!(
        child_fence_step(FenceObservation::WriteMatched(matched)),
        FenceStep::Allow
    ))
}

/// After an unmatched write, only absence of the same parent permits publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_fence_parent_result_rule(observed, result)))]
pub fn child_fence_parent_result<T, E>(observed: Result<Option<T>, E>) -> Result<bool, E> {
    let parent = observed?;
    Ok(matches!(
        child_fence_step(FenceObservation::ParentPresent(parent.is_some())),
        FenceStep::Allow
    ))
}

/// A retirement participant must belong to both the same Sandbox and the same owner.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees => ensures retirement_participant_identity(parent, owner, child_parent, child_owner, agrees)))]
pub fn retirement_participant_matches(
    parent: &str,
    owner: &str,
    child_parent: &str,
    child_owner: &str,
) -> bool {
    parent == child_parent && owner == child_owner
}

/// One Agent below the Sandbox, and whether its open work can be settled without an outside system.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RetirementParticipant<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub debt_is_local: bool,
}

/// A retirement names all Agents only when each of them, at whatever place, belongs to the Sandbox and its owner and has no outside debt.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures retirement_participants_rule(parent, owner, agents, admitted)))]
pub fn every_retirement_participant_matches(
    parent: &str,
    owner: &str,
    agents: &[RetirementParticipant<'_>],
) -> bool {
    let mut admitted = true;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= agents.len(),
            admitted == forall |i: int| 0 <= i < index ==> retirement_participant_admitted(parent, owner, #[trigger] agents@[i]),
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        let agent = agents[index];
        let belongs = retirement_participant_matches(parent, owner, agent.sandbox, agent.owner);
        admitted = admitted && belongs && agent.debt_is_local;
        index += 1;
    }
    admitted
}
