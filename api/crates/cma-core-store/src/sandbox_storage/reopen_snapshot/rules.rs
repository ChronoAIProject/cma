//! Pure decisions of the command inventory that a consented reopening binds.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What one retained command shows. `counted` includes this command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReopenCommand {
    pub counted: usize,
    pub ended: bool,
    pub leased: bool,
    /// No earlier command of the same Agent has this order.
    pub new_order: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReopenCommandRow {
    Bound,
    NotIdle,
    Duplicate,
}

/// Rule — A retained command is bound only when it has ended, has no lease and is one of at most 4,096. Its order may stand once for its Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures reopen_command_row_rule(command, row)))]
pub fn reopen_command_row(command: ReopenCommand) -> ReopenCommandRow {
    if command.counted > 4096 || !command.ended || command.leased {
        return ReopenCommandRow::NotIdle;
    }
    if !command.new_order {
        return ReopenCommandRow::Duplicate;
    }
    ReopenCommandRow::Bound
}

/// Rule — Only an Agent without a lane row has the empty lane. A stored lane is kept as it is, and a row that cannot be read keeps its error.
#[cfg_attr(verus_keep_ghost, verus_spec(lane => ensures stored_lane_rule(stored, empty, lane)))]
pub fn stored_lane<L, E>(stored: Option<Result<L, E>>, empty: L) -> Result<L, E> {
    match stored {
        Some(read) => read,
        None => Ok(empty),
    }
}

/// Rule — The commands of a lane are complete only when their orders are exactly one to the last order of the lane.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures reopen_lane_complete_rule(last_order, orders@, complete)))]
pub fn reopen_lane_complete(last_order: u64, orders: &[u64]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= orders.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] order_in_place(orders@, i),
        decreases orders.len() - index
    ))]
    while index < orders.len() {
        if orders[index] != index as u64 + 1 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!order_in_place(orders@, index as int));
            }
            return false;
        }
        index += 1;
    }
    orders.len() as u64 == last_order
}
