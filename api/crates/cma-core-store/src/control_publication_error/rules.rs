#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Publication<L> {
    Log(L),
    LegacyTurnUnsettled,
    LegacyConflict,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StorageFailure<S, D> {
    Capacity,
    Domain(S),
    Driver(D),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ControlFailure<S, D> {
    TurnUnsettled,
    Conflict,
    Domain(S),
    Driver(D),
}

// Rule — Capacity and unsettled legacy turns share the typed control refusal. Preserve other errors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_publication_failure_rule(error, result)))]
pub fn control_failure<S, D>(error: Publication<StorageFailure<S, D>>) -> ControlFailure<S, D> {
    match error {
        Publication::LegacyTurnUnsettled | Publication::Log(StorageFailure::Capacity) => {
            ControlFailure::TurnUnsettled
        }
        Publication::LegacyConflict => ControlFailure::Conflict,
        Publication::Log(StorageFailure::Domain(error)) => ControlFailure::Domain(error),
        Publication::Log(StorageFailure::Driver(error)) => ControlFailure::Driver(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LogFailure<L> {
    SequenceConflict,
    Conflict,
    Unchanged(L),
}

// Rule — Preserve log errors verbatim and keep legacy sequence refusals distinct from write conflicts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures log_publication_failure_rule(error, result)))]
pub fn log_failure<L>(error: Publication<L>) -> LogFailure<L> {
    match error {
        Publication::LegacyTurnUnsettled => LogFailure::SequenceConflict,
        Publication::LegacyConflict => LogFailure::Conflict,
        Publication::Log(error) => LogFailure::Unchanged(error),
    }
}
