//! Which rows of a captured Agent log a public window may return.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    Page {
        after: u64,
        limit: u16,
    },
    Range {
        after: u64,
        through: u64,
        limit: u16,
    },
    Prefix {
        through: u64,
    },
}

/// A page or range asks for at least one row, at most the page maximum, and in order.
#[cfg_attr(verus_keep_ghost, verus_spec(permitted => ensures log_window_request_rule(window, maximum, permitted)))]
pub fn permits_window(window: Window, maximum: u16) -> bool {
    match window {
        Window::Page { limit, .. } => limit != 0 && limit <= maximum,
        Window::Range {
            after,
            through,
            limit,
        } => limit != 0 && limit <= maximum && after <= through,
        Window::Prefix { .. } => true,
    }
}

/// A page ends at the head. A range or prefix beyond the head is refused unless it is empty.
#[cfg_attr(verus_keep_ghost, verus_spec(bounds => ensures log_window_bounds_rule(window, head, bounds)))]
pub fn window_bounds(window: Window, head: u64) -> Option<(u64, u64)> {
    let (after, through) = match window {
        Window::Page { after, limit } => {
            let after = if after < head { after } else { head };
            let room = head - after;
            let rows = limit as u64;
            (after, after + if rows < room { rows } else { room })
        }
        Window::Range {
            after,
            through,
            limit,
        } => {
            if through < after {
                return None;
            }
            let room = through - after;
            let rows = limit as u64;
            (after, after + if rows < room { rows } else { room })
        }
        Window::Prefix { through } => (0, through),
    };
    if after != through && through > head {
        return None;
    }
    Some((after, through))
}

/// A complete scan keeps the first requested rows of the window and drops every other row.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures log_window_row_rule(window, sequence, rows, kept)))]
pub fn keeps_row(window: Window, sequence: u64, rows: u64) -> bool {
    match window {
        Window::Page { after, limit } => sequence > after && rows < limit as u64,
        Window::Range {
            after,
            through,
            limit,
        } => sequence > after && sequence <= through && rows < limit as u64,
        Window::Prefix { through } => sequence <= through && rows < through,
    }
}

/// A window is returned only with every row between its bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures log_window_complete_rule(rows, after, through, complete)))]
pub fn window_complete(rows: u64, after: u64, through: u64) -> bool {
    after <= through && rows == through - after
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WindowSource<'a, H> {
    Segmented(&'a H),
    Proved,
    Unproved,
}

/// A segmented log always uses its Head. A legacy log is read by position only when it is proved.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures log_window_source_rule(segmented, prefix_proved, source)))]
pub fn window_source<H>(segmented: Option<&H>, prefix_proved: bool) -> WindowSource<'_, H> {
    match segmented {
        Some(head) => WindowSource::Segmented(head),
        None if prefix_proved => WindowSource::Proved,
        None => WindowSource::Unproved,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CompatibilityRows {
    Invalid,
    Exceeded,
    Read(u16),
}

/// The complete compatibility answer is refused before its read when it cannot fit.
#[cfg_attr(verus_keep_ghost, verus_spec(rows => ensures log_window_capacity_rule(after, through, maximum, rows)))]
pub fn compatibility_rows(after: u64, through: u64, maximum: u64) -> CompatibilityRows {
    if through < after {
        return CompatibilityRows::Invalid;
    }
    let count = through - after;
    if count > maximum {
        CompatibilityRows::Exceeded
    } else if count > u16::MAX as u64 {
        CompatibilityRows::Invalid
    } else {
        CompatibilityRows::Read(count as u16)
    }
}

/// Every returned row belongs to the Agent and directly follows the previous one.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures log_window_next_row_rule(agent, owner, sequence, after, rows, next)))]
pub fn next_row(agent: &str, owner: &str, sequence: u64, after: u64, rows: u64) -> bool {
    owner == agent && sequence > after && sequence - after - 1 == rows
}

/// A caller without a byte budget is not charged.
#[cfg_attr(verus_keep_ghost, verus_spec(charged => ensures log_window_bytes_rule(used, size, budget, charged)))]
pub fn charge_row(used: usize, size: usize, budget: usize) -> Option<usize> {
    if budget == usize::MAX {
        return Some(used);
    }
    if used > budget || size > budget - used {
        return None;
    }
    Some(used + size)
}

/// An answer page must be complete inside the captured log.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures log_answer_range_rule(after, limit, maximum, head, end)))]
pub fn answer_range_end(after: u64, limit: u16, maximum: u16, head: u64) -> Option<u64> {
    if limit == 0 || limit > maximum || after > head || limit as u64 > head - after {
        return None;
    }
    Some(after + limit as u64)
}

/// A command may bind only the prefix of its own Agent that holds its turn.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures log_bound_command_rule(agent, bound_agent, turn, through, bound)))]
pub fn command_in_prefix(agent: &str, bound_agent: &str, turn: u64, through: u64) -> bool {
    agent == bound_agent && turn <= through
}

/// The lineage and last position that authorize a prefix.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PrefixAgent<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub creation_worktree: &'a str,
    pub created_at: &'a str,
    pub through: u64,
}

/// A later append is valid. A reused ID or a moved lineage cannot prove the authorized prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures log_prefix_lineage_rule(&stored, &expected, same)))]
pub fn continues_prefix(stored: PrefixAgent<'_>, expected: PrefixAgent<'_>) -> bool {
    stored.id == expected.id
        && stored.owner == expected.owner
        && stored.sandbox == expected.sandbox
        && stored.workspace == expected.workspace
        && stored.worktree == expected.worktree
        && stored.creation_worktree == expected.creation_worktree
        && stored.created_at == expected.created_at
        && stored.through >= expected.through
}
