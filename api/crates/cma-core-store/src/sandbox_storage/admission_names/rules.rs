//! Check the existing live-name lookup before accepting a candidate.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Return the requested candidate only when no live row holds its name.
#[cfg_attr(verus_keep_ghost, verus_spec(choice => ensures unoccupied_name_rule(candidate, live_row, choice)))]
pub fn unoccupied_name<T, R>(candidate: T, live_row: Option<R>) -> Option<T> {
    match live_row {
        None => Some(candidate),
        Some(_) => None,
    }
}

/// Accept the exact candidate only after a successful empty lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures name_lookup_result_rule(candidate, observed, result)))]
pub fn name_lookup_result<T, R, E>(
    candidate: T,
    observed: Result<Option<R>, E>,
) -> Result<Option<T>, E> {
    Ok(unoccupied_name(candidate, observed?))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LiveNameLookup<'a> {
    pub owner: (&'static str, &'a str),
    pub name: (&'static str, &'a str),
    pub retired_at: &'static str,
    pub projection: (&'static str, i32),
}

/// Look up the exact owner and candidate, observing only the matching retained ID.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures live_name_lookup_rule(owner, name, plan)))]
pub fn live_name_lookup<'a>(owner: &'a str, name: &'a str) -> LiveNameLookup<'a> {
    LiveNameLookup {
        owner: ("owner", owner),
        name: ("name", name),
        retired_at: "retired_at",
        projection: ("_id", 1),
    }
}

/// The two kinds of name that an admission can ask for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NameMode {
    Exact,
    Allocate,
}

/// The name to look up next: the requested one, or the allocated one with this number.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NameCandidate {
    Requested,
    Numbered(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NameStep<T> {
    Free(T),
    Taken,
    Next(NameCandidate),
    Exhausted,
}

/// Rule — An exact request looks up only its own name. An allocation begins with number one.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures first_candidate_rule(mode, first)))]
pub fn first_candidate(mode: NameMode) -> NameCandidate {
    match mode {
        NameMode::Exact => NameCandidate::Requested,
        NameMode::Allocate => NameCandidate::Numbered(1),
    }
}

/// Rule — A free name ends the search with exactly this name. A taken exact name ends it without one. Only a taken allocated name goes on, with the next number. A failed lookup ends the search with its error.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures name_step_rule(asked, candidate, observed, step)))]
pub fn name_step<T, R, E>(
    asked: NameCandidate,
    candidate: T,
    observed: Result<Option<R>, E>,
) -> Result<NameStep<T>, E> {
    match (name_lookup_result(candidate, observed), asked) {
        (Err(error), _) => Err(error),
        (Ok(Some(name)), _) => Ok(NameStep::Free(name)),
        (Ok(None), NameCandidate::Requested) => Ok(NameStep::Taken),
        (Ok(None), NameCandidate::Numbered(number)) => {
            if number < u64::MAX {
                Ok(NameStep::Next(NameCandidate::Numbered(number + 1)))
            } else {
                Ok(NameStep::Exhausted)
            }
        }
    }
}
