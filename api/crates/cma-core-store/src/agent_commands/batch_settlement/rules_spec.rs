verus! {
    pub open spec fn valid_retirement_rule(has_operation: bool, readable_time: bool, cutoff: u64, last_seq: u64, in_turn: bool, valid: bool) -> bool {
        valid <==> {
            &&& has_operation
            &&& readable_time
            &&& last_seq <= cutoff
            &&& in_turn ==> last_seq < cutoff
        }
    }

    pub open spec fn possible_budget_rule(read: Option<bool>, may: bool) -> bool {
        may <==> read != Some(false)
    }

    pub open spec fn released_reservation_rule(sent: bool, read: Option<bool>, released: bool) -> bool {
        released <==> !sent && read != Some(false)
    }
}
