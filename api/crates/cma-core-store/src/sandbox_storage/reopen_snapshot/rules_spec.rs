verus! {
pub open spec fn reopen_command_row_rule(command: ReopenCommand, row: ReopenCommandRow) -> bool {
    let idle = command.counted <= 4096 && command.ended && !command.leased;
    match row {
        ReopenCommandRow::Bound => idle && command.new_order,
        ReopenCommandRow::NotIdle => !idle,
        ReopenCommandRow::Duplicate => idle && !command.new_order,
    }
}

pub open spec fn stored_lane_rule<L, E>(stored: Option<Result<L, E>>, empty: L, lane: Result<L, E>) -> bool {
    match stored {
        Some(read) => lane == read,
        None => lane == Ok::<L, E>(empty),
    }
}

/// The orders of a lane start at one and have no gap.
pub open spec fn order_in_place(orders: Seq<u64>, i: int) -> bool {
    orders[i] == i + 1
}

pub open spec fn reopen_lane_complete_rule(last_order: u64, orders: Seq<u64>, complete: bool) -> bool {
    complete <==> orders.len() == last_order && forall |i: int| 0 <= i < orders.len() ==> #[trigger] order_in_place(orders, i)
}
}
