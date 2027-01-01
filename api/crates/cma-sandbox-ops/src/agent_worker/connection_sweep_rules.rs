#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("connection_sweep_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StalledAdmissions {
    #[default]
    Initial,
    One,
    Two,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConnectionSliceStart<Key> {
    pub cursor: Option<Key>,
    pub stalls: StalledAdmissions,
    pub rewound: bool,
}

/// Rule — A retained cursor consumes one stall opportunity. At two stalls
/// the next admission clears that cursor and starts counting again.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures connection_slice_start_rule(cursor, stalls, start)))]
pub fn start_connection_slice<Key>(
    cursor: Option<Key>,
    stalls: StalledAdmissions,
) -> ConnectionSliceStart<Key> {
    let (cursor, stalls, rewound) = match (stalls, cursor) {
        (StalledAdmissions::Two, _) => (None, StalledAdmissions::Initial, true),
        (StalledAdmissions::Initial, cursor @ Some(_)) => (cursor, StalledAdmissions::One, false),
        (StalledAdmissions::One, cursor @ Some(_)) => (cursor, StalledAdmissions::Two, false),
        (stalls, None) => (None, stalls, false),
    };
    ConnectionSliceStart {
        cursor,
        stalls,
        rewound,
    }
}

/// Rule — Only a resumable visit in Store order advances past its original Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(cursor => ensures connection_visit_cursor_rule(agent, promoted, resumable, cursor)))]
pub fn connection_visit_cursor(agent: &str, promoted: bool, resumable: bool) -> Option<&str> {
    if resumable && !promoted {
        Some(agent)
    } else {
        None
    }
}

/// Rule — A sweep yields at the slice deadline only while the original page
/// still has unvisited candidates. The whole-sweep call has no time cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(yield_now => ensures connection_slice_budget_rule(remaining, timing, yield_now)))]
pub fn connection_slice_should_yield(remaining: usize, timing: Option<(u128, u128)>) -> bool {
    remaining != 0 && matches!(timing, Some((elapsed, budget)) if elapsed >= budget)
}
