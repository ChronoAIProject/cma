use super::completeness_rules::retained_text_matches;
use crate::completeness_contract::compare_utf8;
use std::cmp::Ordering::Equal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_publish_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MeasuredHead<'a> {
    pub fact: &'a str,
    pub revision: u64,
    pub event: &'a str,
    pub digest: &'a str,
    pub evidence: &'a str,
    pub input: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_head_matches_rule(actual, expected, same_resource, result)
))]
pub fn measured_head_matches(
    actual: Option<MeasuredHead<'_>>,
    expected: Option<MeasuredHead<'_>>,
    same_resource: bool,
) -> bool {
    match (actual, expected) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            same_resource
                && a.revision == b.revision
                && matches!(compare_utf8(a.fact, b.fact), Equal)
                && matches!(compare_utf8(a.event, b.event), Equal)
                && matches!(compare_utf8(a.digest, b.digest), Equal)
                && matches!(compare_utf8(a.evidence, b.evidence), Equal)
                && matches!(compare_utf8(a.input, b.input), Equal)
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_input_unchanged_rule(previous, proposed, result)
))]
pub fn measured_input_unchanged(previous: Option<&str>, proposed: Option<&str>) -> bool {
    match proposed {
        None => false,
        Some(digest) => retained_text_matches(previous, digest),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicationWrite {
    Hold,
    Fact,
    Unchanged,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicationAction {
    pub retain_manifest: bool,
    pub write: PublicationWrite,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_publish_action_rule(predecessor_matches, unchanged, held, advance, result)
))]
pub fn measured_publish_action(
    predecessor_matches: bool,
    unchanged: bool,
    held: bool,
    advance: bool,
) -> Option<PublicationAction> {
    if !predecessor_matches {
        return None;
    }
    let write = if held {
        PublicationWrite::Hold
    } else if unchanged {
        PublicationWrite::Unchanged
    } else {
        PublicationWrite::Fact
    };
    Some(PublicationAction {
        retain_manifest: !unchanged || held || !advance,
        write,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeasuredPositions {
    pub next: u64,
    pub replay: u64,
    pub replay_turn: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_position_update_rule(current, replay, minute_end, floor, result)
))]
pub fn measured_position_update(
    current: MeasuredPositions,
    replay: bool,
    minute_end: u64,
    floor: u64,
) -> MeasuredPositions {
    if replay {
        let replay = if minute_end >= current.next {
            floor.min(current.next)
        } else {
            minute_end
        };
        MeasuredPositions {
            replay,
            replay_turn: false,
            ..current
        }
    } else {
        MeasuredPositions {
            next: minute_end,
            replay_turn: current.replay < minute_end,
            ..current
        }
    }
}
