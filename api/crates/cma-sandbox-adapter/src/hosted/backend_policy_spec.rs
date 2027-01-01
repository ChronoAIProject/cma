verus! {
pub open spec fn stamp_key(stamp: MutationStamp<'_>) -> (u64, Seq<char>, Seq<char>) {
    (stamp.fence, stamp.operation@, stamp.slot@)
}
pub open spec fn restart_receipt_rule(requested: MutationStamp<'_>, observed: MutationStamp<'_>, conversation: &str, returned: &str, accepted: bool) -> bool {
    accepted <==> (stamp_key(requested), conversation@) == (stamp_key(observed), returned@)
}
pub open spec fn stop_receipt_rule(requested: MutationStamp<'_>, observed: MutationStamp<'_>, live: u32, accepted: bool) -> bool {
    accepted <==> (stamp_key(requested) == stamp_key(observed) && live == 0)
}
pub open spec fn scoped_home_routes_missing_rule(configured: bool, scoped: bool, missing: bool) -> bool {
    missing <==> (!configured && scoped)
}
pub open spec fn funded_deadline_rule(funded: Option<u64>, deadline: bool) -> bool {
    deadline <==> funded is Some
}
}
