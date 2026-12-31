//! Which queued owner messages a log projection still holds.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("projected_queue_spec.rs");

// Rule — A turn may start from a queued message only when that message lies before the turn and is still unconsumed.
#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    ensures queued_origin_rule(origin, held, row, open),
))]
pub fn queued_origin_is_open(origin: Option<u64>, held: bool, row: u64) -> bool {
    match origin {
        Some(sequence) => sequence < row && held,
        None => true,
    }
}

// Rule — A queued message is certified when it lies inside the projected log and the projection holds it with the same content.
#[cfg_attr(verus_keep_ghost, verus_spec(certified =>
    ensures queued_source_rule(sequence, through, held, certified),
))]
pub fn queued_source_is_certified(sequence: u64, through: u64, held: bool) -> bool {
    sequence > 0 && sequence <= through && held
}

// Rule — The projected queue has as many messages as the Agent, at most the limit, in increasing order and inside the log. Each one is queued at the Agent with the same content.
#[cfg_attr(verus_keep_ghost, verus_spec(projected =>
    ensures projected_queue_rule(rows@, through, queued, limit, same_content, projected),
))]
pub fn queue_is_projected(
    rows: &[u64],
    through: u64,
    queued: usize,
    limit: usize,
    same_content: bool,
) -> bool {
    if rows.len() > limit || rows.len() != queued || !same_content {
        return false;
    }
    let mut previous = 0;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows@.len(),
            index == 0 ==> previous == 0,
            index > 0 ==> previous == rows@[index - 1],
            forall |i: int| 0 <= i < index ==> 1 <= #[trigger] rows@[i] <= through,
            forall |i: int| 0 <= i < index ==> #[trigger] rows@[i] <= previous,
            forall |i: int, j: int| 0 <= i < j < index ==> #[trigger] rows@[i] < #[trigger] rows@[j],
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if row <= previous || row > through {
            return false;
        }
        previous = row;
        index += 1;
    }
    true
}
