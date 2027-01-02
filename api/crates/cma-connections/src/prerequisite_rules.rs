//! Repository authority that must be checked before the general service roster.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prerequisite_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct MissingRepositoryBroker;

// Rule — A retained repository selection requires its configured broker before owner or service checks.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures repository_probe_result(selected, broker, result),
))]
pub fn repository_probe<R, B>(
    selected: Option<R>,
    broker: Option<B>,
) -> Result<Option<(R, B)>, MissingRepositoryBroker> {
    match selected {
        None => Ok(None),
        Some(repository) => match broker {
            None => Err(MissingRepositoryBroker),
            Some(broker) => Ok(Some((repository, broker))),
        },
    }
}
