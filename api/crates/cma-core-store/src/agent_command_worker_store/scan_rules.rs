//! How far one scan over open commands has come. IDs are compared in the order of their stored texts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("scan_rules_spec.rs");

use crate::agent_access_requests::collections::bytes_precede;

// Rule — The cursor of a scan is a text that comes after the cursor before it and not before the last row that was read.
#[cfg_attr(verus_keep_ghost, verus_spec(forward => ensures scan_cursor_rule(cursor, last, next, forward)))]
pub fn scan_cursor_goes_on(cursor: Option<&str>, last: Option<&str>, next: Option<&str>) -> bool {
    let Some(next) = next else {
        return true;
    };
    let covers_rows = match last {
        Some(last) => !bytes_precede(next.as_bytes(), last.as_bytes()),
        None => true,
    };
    let from = match cursor {
        Some(cursor) => cursor,
        None => "",
    };
    bytes_precede(from.as_bytes(), next.as_bytes()) && covers_rows
}

// Rule — A list of IDs holds no more rows than were asked for. It goes on only when it is full, and then after its last row.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures listed_page_rule(limit, rows, last, next, exact)))]
pub fn listed_page(limit: u16, rows: usize, last: Option<&str>, next: Option<&str>) -> bool {
    let limit = limit as usize;
    match (last, next) {
        (_, None) => rows <= limit,
        (Some(last), Some(next)) => rows == limit && last == next,
        (None, Some(_)) => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Frontier {
    /// Both scans reached their end.
    Open,
    First,
    Second,
}

// Rule — Two scans together have come as far as the one that is behind. A scan that reached its end is not behind.
#[cfg_attr(verus_keep_ghost, verus_spec(frontier => ensures scan_frontier_rule(first, second, frontier)))]
pub fn scan_frontier(first: Option<&str>, second: Option<&str>) -> Frontier {
    match (first, second) {
        (None, None) => Frontier::Open,
        (Some(_), None) => Frontier::First,
        (None, Some(_)) => Frontier::Second,
        (Some(first), Some(second)) => {
            if bytes_precede(second.as_bytes(), first.as_bytes()) {
                Frontier::Second
            } else {
                Frontier::First
            }
        }
    }
}

// Rule — A row counts only up to the place that both scans have reached.
#[cfg_attr(verus_keep_ghost, verus_spec(inside => ensures inside_frontier_rule(id, frontier, inside)))]
pub fn inside_frontier(id: &str, frontier: Option<&str>) -> bool {
    match frontier {
        Some(frontier) => !bytes_precede(frontier.as_bytes(), id.as_bytes()),
        None => true,
    }
}
