//! Whether a started Agent may still be published from the row that this transaction read.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A start continues only while nobody asked it to stop, and before its lease and its deadline end.
#[cfg_attr(verus_keep_ghost, verus_spec(continues => ensures ready_start_rule(stop_asked, live, continues)))]
pub fn start_continues(stop_asked: bool, live: bool) -> bool {
    !stop_asked && live
}

// Rule — The row still holds the claimed operation under the claimed receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures ready_claim_rule(operation, receiver, held)))]
pub fn claim_held(operation: bool, receiver: bool) -> bool {
    operation && receiver
}

// Rule — The Agent is the claimed one, or differs from it only by the titles that its owner set.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures ready_record_rule(same, titled, accepted)))]
pub fn record_accepted(same: bool, titled: bool) -> bool {
    same || titled
}

// Rule — The first command and its hold are those of the claim, and an admitted command still waits for this start.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures ready_waiting_rule(same, admitted, pending, hold, waits)))]
pub fn command_waits(same: bool, admitted: bool, pending: bool, hold: bool) -> bool {
    same && (!admitted || pending) && hold
}

/// The fields of a candidate returned by the startup liveness read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LiveStartup<'a> {
    pub id: Option<&'a str>,
    pub revision: Option<i64>,
    pub status: Option<&'a str>,
    pub cleanup: bool,
    pub history_sealed: bool,
    pub lease_until: Option<i64>,
    pub deadline: Option<i64>,
}

// Rule — Only the observed starting Agent without cleanup or a history seal is live, strictly before both limits at the returned server time.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures startup_live_row_rule(row, id, revision, now, live)))]
pub fn live_startup_at(row: &LiveStartup<'_>, id: &str, revision: i64, now: Option<i64>) -> bool {
    let (
        Some(stored_id),
        Some(stored_revision),
        Some(status),
        Some(until),
        Some(deadline),
        Some(now),
    ) = (
        row.id,
        row.revision,
        row.status,
        row.lease_until,
        row.deadline,
        now,
    )
    else {
        return false;
    };
    stored_id == id
        && stored_revision == revision
        && status == "starting"
        && !row.cleanup
        && !row.history_sealed
        && now < until
        && now < deadline
}
