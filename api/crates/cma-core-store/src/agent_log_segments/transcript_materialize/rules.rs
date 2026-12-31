#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Keep the earliest remaining point from two optional source positions.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures transcript_earlier_point_rule(left, right, after, result),
))]
pub fn earlier_point(left: Option<u64>, right: Option<u64>, after: Option<u64>) -> Option<u64> {
    let left = match (left, after) {
        (Some(point), Some(previous)) if point <= previous => None,
        (point, _) => point,
    };
    let right = match (right, after) {
        (Some(point), Some(previous)) if point <= previous => None,
        (point, _) => point,
    };
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(point), None) | (None, Some(point)) => Some(point),
        (None, None) => None,
    }
}

/// Return the ordered distinct original positions used by the transcript header.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures transcript_header_points_rule(turn, owner, metadata, ending, result@),
))]
pub fn header_points(
    turn: u64,
    owner: u64,
    metadata: Option<u64>,
    ending: Option<u64>,
) -> Vec<u64> {
    let mut points = Vec::new();
    let first = turn.min(owner);
    let required = Some(first);
    let optional = earlier_point(metadata, ending, None);
    let Some(first) = earlier_point(required, optional, None) else {
        return points;
    };
    points.push(first);
    let Some(second) = next_point(turn, owner, metadata, ending, first) else {
        return points;
    };
    points.push(second);
    let Some(third) = next_point(turn, owner, metadata, ending, second) else {
        return points;
    };
    points.push(third);
    if let Some(fourth) = next_point(turn, owner, metadata, ending, third) {
        points.push(fourth);
    }
    points
}

/// Select the first original position strictly beyond the last emitted point.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures transcript_next_point_rule(turn, owner, metadata, ending, after, result),
))]
pub fn next_point(
    turn: u64,
    owner: u64,
    metadata: Option<u64>,
    ending: Option<u64>,
    after: u64,
) -> Option<u64> {
    let required = earlier_point(Some(turn), Some(owner), Some(after));
    let optional = earlier_point(metadata, ending, Some(after));
    earlier_point(required, optional, Some(after))
}
