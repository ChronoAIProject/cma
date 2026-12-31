verus! {
pub open spec fn placement_loss_reason_rule(current: Option<bool>, reason: &str) -> bool {
    &&& (reason@ == "placement expired or withdrawn"@) <==> current is None
    &&& (reason@ == "shard left the lease member"@) <==> current == Some(false)
    &&& (reason@ == "placement deadline passed or its watch closed"@) <==> current == Some(true)
}
}
