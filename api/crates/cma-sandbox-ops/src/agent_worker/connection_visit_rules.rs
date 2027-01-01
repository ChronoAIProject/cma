use super::connection_sweep_rules::connection_visit_cursor;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_visit_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConnectionVisitObservation<Error> {
    Completed,
    Corrupt,
    Refused(Error),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConnectionVisitProgress<'a> {
    pub warn: bool,
    pub resume_in_order: bool,
    pub cursor: Option<&'a str>,
}

/// Rule — Preserve the first ordinary refusal. A completed or corrupt row
/// advances only in original order on a resumable visit and retains the same ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_visit_progress_rule(observation, agent, promoted, resumable, result)))]
pub fn connection_visit_progress<Error>(
    observation: ConnectionVisitObservation<Error>,
    agent: &str,
    promoted: bool,
    resumable: bool,
) -> Result<ConnectionVisitProgress<'_>, Error> {
    let warn = match observation {
        ConnectionVisitObservation::Completed => false,
        ConnectionVisitObservation::Corrupt => true,
        ConnectionVisitObservation::Refused(error) => return Err(error),
    };
    Ok(ConnectionVisitProgress {
        warn,
        resume_in_order: promoted,
        cursor: connection_visit_cursor(agent, promoted, resumable),
    })
}
