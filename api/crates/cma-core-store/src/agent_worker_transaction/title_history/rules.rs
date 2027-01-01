//! Decide whether owner titles are the whole difference between a startup claim and the present Agent.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The end of the log and the revision, when the startup was claimed and now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TitleSpan {
    pub after: u64,
    pub through: u64,
    pub claimed: u64,
    pub current: u64,
}

/// The present Agent that the last title must have produced.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TitledAgent<'a> {
    pub agent: &'a str,
    pub title: Option<&'a str>,
    pub updated_at: &'a str,
}

/// One log entry; its title and source are there only for a title event.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LoggedTitle<'a> {
    pub seq: u64,
    pub agent: &'a str,
    pub title: Option<(&'a str, &'a str)>,
    pub appended_at: &'a str,
}

// Rule — The Agent moved on, by one revision for each new entry, and kept its first message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_history_span_rule(span, same_first, result)))]
pub fn advanced_by_entries(span: TitleSpan, same_first: bool) -> bool {
    span.through > span.after
        && span.current >= span.claimed
        && span.current - span.claimed == span.through - span.after
        && same_first
}

// Rule — The present skills are taken over only for a claim without skills and with a matching pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_history_pin_rule(unresolved, pinned, result)))]
pub fn takes_new_pin(unresolved: bool, pinned: bool) -> bool {
    unresolved && pinned
}

// Rule — The entries so far and this one are owner titles of this Agent where they follow the claim, and the last one is the title and the time of the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_history_entry_rule(before, span, now, owner, entry, result)))]
pub fn title_entry(
    before: bool,
    span: TitleSpan,
    now: TitledAgent<'_>,
    owner: &str,
    entry: LoggedTitle<'_>,
) -> bool {
    if entry.seq <= span.after {
        return before;
    }
    let Some((title, source)) = entry.title else {
        return false;
    };
    let shown = match now.title {
        Some(shown) => shown == title && now.updated_at == entry.appended_at,
        None => false,
    };
    before && entry.agent == now.agent && source == owner && (entry.seq < span.through || shown)
}

// Rule — A page starts where the last one ended, until the end of the log is reached.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures title_history_page_rule(cursor, through, size, next)))]
pub fn next_page(cursor: u64, through: u64, size: u16) -> Option<u64> {
    let next = cursor.saturating_add(size as u64);
    if next < through {
        Some(next)
    } else {
        None
    }
}
