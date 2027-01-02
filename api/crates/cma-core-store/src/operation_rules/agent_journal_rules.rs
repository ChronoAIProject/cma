//! Project the observed retained Agent effect journal for the control checks.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_journal_rules_spec.rs");

// Rule — Preserve all ten markers. A readable work record keeps each array length independently, and an unreadable record supplies neither length.
#[cfg_attr(verus_keep_ghost, verus_spec(observation => ensures
    agent_journal_observation_result(model, retained, work, observation),
))]
pub fn agent_journal_observation<E>(
    model: [bool; 4],
    retained: [bool; 6],
    work: Result<[Result<usize, E>; 2], E>,
) -> ([bool; 10], [Option<usize>; 2]) {
    let [open, recoveries, cleanup, restart] = model;
    let [payload, provenance, ready, purge, failure, stop] = retained;
    let markers = [
        open, recoveries, cleanup, restart, payload, provenance, ready, purge, failure, stop,
    ];
    let arrays = match work {
        Err(_) => [None, None],
        Ok([receipts, debt]) => [
            match receipts {
                Ok(count) => Some(count),
                Err(_) => None,
            },
            match debt {
                Ok(count) => Some(count),
                Err(_) => None,
            },
        ],
    };
    (markers, arrays)
}
