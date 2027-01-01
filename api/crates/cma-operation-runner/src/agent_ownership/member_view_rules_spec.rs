verus! {

pub open spec fn member_observation_source_result<T>(source: Option<T>, result: Result<T, ()>) -> bool {
    &&& (result is Ok <==> source is Some)
    &&& (result matches Ok(observed) ==> source == Some(observed))
}

pub open spec fn observed_name_result(length: usize, max: usize, has_control: bool, valid: bool) -> bool {
    valid <==> 0 < length <= max && !has_control
}

pub open spec fn full_page_result(taken: usize, limit: usize, full: bool) -> bool {
    full <==> taken >= limit
}

pub open spec fn live_pair_result(found: usize, readable: usize, named: usize, live: bool) -> bool {
    live <==> found == named && readable == named
}

pub open spec fn owner_row_result(requested: bool, repeated: bool, counts: bool) -> bool {
    counts <==> requested && !repeated
}

pub open spec fn both_names_result(sender: bool, recipient: bool, holds: bool) -> bool {
    holds <==> sender && recipient
}

pub open spec fn observed_owner_result(
    requested: bool, repeated: bool, named: bool, holds: bool,
) -> bool {
    holds <==> requested && !repeated && named
}

} // verus!
