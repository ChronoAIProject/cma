//! Local retry admission for a known-aborted Workspace wait claim.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scheduler_retry_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_RETAINED: usize = 1_024;

// Rule — Admit only a newer revision for an existing Agent, or an initial revision unless the retained table is at its cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_retry_admission_rule(retained, candidate, count, result)))]
pub fn scheduler_retry_admission(retained: Option<u64>, candidate: u64, count: usize) -> bool {
    match retained {
        Some(revision) => candidate > revision,
        None => count != MAX_RETAINED,
    }
}

// Rule — The first attempt byte selects 100 to 250 milliseconds of stable retry delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_retry_delay_rule(first, result)))]
pub fn scheduler_retry_delay(first: u8) -> u64 {
    100 + u64::from(first) % 151
}

// Rule — Reap only the same spent revision. Any renewed, pending or missing entry must remain untouched.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_retry_reap_rule(retained, confirmed, result)))]
pub fn scheduler_retry_reap(retained: Option<(u64, bool)>, confirmed: u64) -> bool {
    retained == Some((confirmed, false))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const REAP_BATCH: usize = 16;

// Rule — Only a pending retry is due, including at the exact deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_retry_due_rule(pending, before_deadline, result)))]
pub fn scheduler_retry_due(pending: bool, before_deadline: bool) -> bool {
    pending && !before_deadline
}

// Rule — Scan for spent retries only when the table is full, the delay passed and no reap is running.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_retry_reap_start_rule(reaping, entries, before_reap, result)))]
pub fn scheduler_retry_reap_start(reaping: bool, entries: usize, before_reap: bool) -> bool {
    !reaping && entries >= MAX_RETAINED && !before_reap
}

// Rule — Select the first sixteen spent and idle retries from the original circular scan order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduler_retry_reap_selection_rule(rows, &result)))]
pub fn scheduler_retry_reap_selection(rows: &[(bool, bool)]) -> Vec<usize> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(selected@ =~= Seq::<usize>::empty());
        reveal_with_fuel(scheduler_retry_reap_prefix, 2);
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= rows.len(),
        selected@ == scheduler_retry_reap_prefix(rows@, index as int),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let (pending, in_flight) = rows[index];
        if !pending && !in_flight && selected.len() < REAP_BATCH {
            selected.push(index);
        }
        index += 1;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reveal_with_fuel(scheduler_retry_reap_prefix, 2); }
    }
    selected
}
