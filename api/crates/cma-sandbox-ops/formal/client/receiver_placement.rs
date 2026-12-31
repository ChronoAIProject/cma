use cma_sandbox_ops::worker::receiver_placement_rules::placement_loss_reason;

verus! {
pub fn check_placement_loss_reason_rule(current: Option<bool>) {
    let reason = placement_loss_reason(current);
    let missing = placement_loss_reason(None);
    let moved = placement_loss_reason(Some(false));
    let held = placement_loss_reason(Some(true));
    let ghost expected = match current {
        None => "placement expired or withdrawn",
        Some(false) => "shard left the lease member",
        Some(true) => "placement deadline passed or its watch closed",
    };
    assert(reason@ == expected@ && missing@ == "placement expired or withdrawn"@ && moved@ == "shard left the lease member"@ && held@ == "placement deadline passed or its watch closed"@); // checks placement_loss_reason_rule with receiver_placement::check_placement_loss_reason_rule in receiver_placement::placement_loss_reason_rule
}
}
