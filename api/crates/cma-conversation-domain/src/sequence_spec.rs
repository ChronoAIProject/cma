verus! {

pub open spec fn next_log_sequence_rule(cursor: u64, floor: u64, next: u64) -> bool {
    &&& next >= cursor && next >= floor
    &&& (cursor == u64::MAX || floor == u64::MAX) ==> next == u64::MAX
    &&& (cursor < u64::MAX && floor < u64::MAX) ==> {
        &&& next > cursor && next > floor
        &&& next as int - 1 == cursor || next as int - 1 == floor
    }
}

pub open spec fn observe_log_sequence_rule(cursor: u64, tail: u64, observed: u64) -> bool {
    &&& observed >= cursor && observed >= tail
    &&& observed == cursor || observed == tail
}

pub open spec fn forgotten_resource_rule(resource_id: &str, key: &str) -> bool {
    key@ == resource_id@
}

} // verus!
