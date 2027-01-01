verus! {

pub open spec fn reuse_entry_count_rule(before: i64, last: i64, fits: bool) -> bool {
    fits <==> last <= before + 1
}

pub open spec fn reuse_entry_rule(entry: Option<MessageChange>, queued: bool) -> bool {
    queued <==> entry == Some(MessageChange { state: FirstMessageDelivery::Queued, recovery: 0 })
}

} // verus!
