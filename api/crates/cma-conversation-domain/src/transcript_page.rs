//! Bounds of one page of a transcript that was read from one verified log head.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transcript_page_spec.rs");

// Rule — A page is either the first one or names its turn, position and head together, and it holds at most 32 rows.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures transcript_page_shape_rule(turn, after, through, limit, accepted),
))]
pub fn valid_transcript_page(
    turn: Option<u64>,
    after: Option<u64>,
    through: Option<u64>,
    limit: u16,
) -> bool {
    (1..=32).contains(&limit)
        && match (turn, after, through) {
            (None, None, None) => true,
            (Some(turn), Some(after), Some(through)) => turn != 0 && after < through,
            _ => false,
        }
}

// Rule — The first page names no head. A continuation must name the head of this exact snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures transcript_page_head_rule(requested, source, matched),
))]
pub fn transcript_page_matches_head(requested: Option<u64>, source: u64) -> bool {
    match requested {
        Some(head) => head == source,
        None => true,
    }
}

// Rule — The position lies inside the selected turn, and the page stops at its limit or at the end of the turn, whichever comes first.
#[cfg_attr(verus_keep_ghost, verus_spec(through =>
    ensures transcript_page_end_rule(before_turn, after, end, limit, through),
))]
pub fn transcript_page_end(before_turn: u64, after: u64, end: u64, limit: u16) -> Option<u64> {
    if after < before_turn || after >= end {
        return None;
    }
    let limit = limit as u64;
    Some(if limit < end - after {
        after + limit
    } else {
        end
    })
}

// Rule — A page holds the messages after its position. The first page of a turn also holds the earlier queued owner message.
#[cfg_attr(verus_keep_ghost, verus_spec(included =>
    ensures transcript_page_message_rule(before_turn, after, through, message, included),
))]
pub fn transcript_page_includes_message(
    before_turn: u64,
    after: u64,
    through: u64,
    message: u64,
) -> bool {
    message <= through && (message > after || (after == before_turn && message <= before_turn))
}

// Rule — An unfinished turn continues at the end of this page. A finished turn continues at the next turn, if there is one.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures transcript_page_successor_rule(turn, through, end, next_turn, next),
))]
pub fn transcript_page_successor(
    turn: u64,
    through: u64,
    end: u64,
    next_turn: Option<u64>,
) -> Option<(u64, u64)> {
    if through < end {
        return Some((turn, through));
    }
    let sequence = next_turn?;
    Some((sequence, end))
}
