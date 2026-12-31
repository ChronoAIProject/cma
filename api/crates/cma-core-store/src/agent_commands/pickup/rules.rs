//! Owner scope and cursor rules for pending Interrupt discovery.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PendingQuery<'a, Scope, Cursor> {
    pub owners: Option<Scope>,
    pub after: Option<Cursor>,
    pub limit: i64,
    pub queue_live_after: &'a str,
    pub lease_expired_at: &'a str,
}

// Rule — An explicit empty owner scope admits no discovery. Unscoped discovery and a nonempty scope both query.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures pickup_has_scope(owners, query)))]
pub fn permits_discovery(owners: Option<usize>) -> bool {
    !matches!(owners, Some(0))
}

// Rule — A cursor names the last row of a full page, never a preceding or later row.
#[cfg_attr(verus_keep_ghost, verus_spec(writes => ensures pickup_cursor_row(emitted, limit, writes)))]
pub fn writes_cursor(emitted: usize, limit: u16) -> bool {
    limit != 0 && emitted == limit as usize - 1
}

// Rule — Reuse the original scope and exclusive cursor. Both time predicates use the same observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pickup_query_plan(owners, after, limit, now, result)))]
pub fn plan<'a, Scope, Cursor>(
    owners: Option<Scope>,
    after: Option<Cursor>,
    limit: u16,
    now: &'a str,
) -> PendingQuery<'a, Scope, Cursor> {
    PendingQuery {
        owners,
        after,
        limit: limit as i64,
        queue_live_after: now,
        lease_expired_at: now,
    }
}

// Rule — Reuse the checked command and decoded lane only when both observations succeeded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pickup_checked_pair(command, lane, result)))]
pub fn checked_pair<Command, CommandError, Lane, LaneError>(
    command: Result<Command, CommandError>,
    lane: Option<Result<Lane, LaneError>>,
) -> Option<(Command, Lane)> {
    match (command, lane) {
        (Ok(command), Some(Ok(lane))) => Some((command, lane)),
        _ => None,
    }
}

/// Row fields and values that the pending Interrupt index covers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PendingInterrupts {
    pub status: (&'static str, &'static str),
    pub command: (&'static str, &'static str),
}

// Rule — Only a queued Interrupt command is pending.
#[cfg_attr(verus_keep_ghost, verus_spec(pending => ensures pending_interrupt_rows_rule(pending)))]
pub fn pending_interrupts() -> PendingInterrupts {
    PendingInterrupts {
        status: ("status", "queued"),
        command: ("record.receipt.envelope.command.type", "interrupt"),
    }
}
