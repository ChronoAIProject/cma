//! Coordinates that authorize reuse or require a new capacity recovery publication.

use super::result_rules::ResultPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("current_result_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ResultPosition {
    pub revision: u64,
    pub sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CurrentResultAction {
    CheckRetainedAgent,
    ReadCurrentPublication,
    Refuse,
}

/// A completed result can advance on either axis and requires an exact current witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures current_result_action_rule(retained, current, phase, result)))]
pub fn current_result_action(
    retained: ResultPosition,
    current: ResultPosition,
    phase: ResultPhase,
) -> CurrentResultAction {
    if retained.revision == current.revision && retained.sequence == current.sequence {
        CurrentResultAction::CheckRetainedAgent
    } else if matches!(phase, ResultPhase::Completed)
        && retained.revision <= current.revision
        && retained.sequence <= current.sequence
    {
        CurrentResultAction::ReadCurrentPublication
    } else {
        CurrentResultAction::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures current_result_publication_rule(current, revision, sequence, result)))]
pub fn current_result_publication_matches(
    current: ResultPosition,
    revision: i64,
    sequence: i64,
) -> bool {
    revision >= 0
        && sequence >= 0
        && revision as u64 == current.revision
        && sequence as u64 == current.sequence
}
