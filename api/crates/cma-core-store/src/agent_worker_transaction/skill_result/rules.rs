//! Decide whether a skill result is published under a guard of its parents.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Why a skill result is refused before its parents are compared.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillResultRefusal {
    GuardMismatch,
    ParentMissing,
}

// Rule — A guard is given exactly when the result needs one, and the given guard is the one that is checked.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_result_guard_rule(required, guard, result)))]
pub fn needed_guard<G>(required: bool, guard: Option<G>) -> Result<Option<G>, SkillResultRefusal> {
    if required == guard.is_some() {
        Ok(guard)
    } else {
        Err(SkillResultRefusal::GuardMismatch)
    }
}

// Rule — A parent that is not stored refuses the result, and a stored parent is handed on unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_parent_stored_rule(row, result)))]
pub fn stored_parent<T>(row: Option<T>) -> Result<T, SkillResultRefusal> {
    match row {
        Some(parent) => Ok(parent),
        None => Err(SkillResultRefusal::ParentMissing),
    }
}
