use cma_conversation_service::capacity::{active_entry, active_watermark, can_observe_attachment};

verus! {

pub fn check_can_observe_attachment(generation: u64, fence: u64) {
    let actual = can_observe_attachment(generation, fence);
    let first = can_observe_attachment(1, 1);
    let zero = can_observe_attachment(0, 1);
    let absent = can_observe_attachment(1, 0);
    assert(first && !zero && !absent && (actual <==> generation > 0 && fence > 0)); // checks can_observe_attachment_rule with check_can_observe_attachment in recovery_observation_boundaries
}

pub fn check_active_watermark(generation: u64, fence: u64, watermark: Option<(u64, u64, bool)>) {
    let actual = active_watermark(generation, fence, watermark);
    let live = active_watermark(3, 7, Some((3, 7, false)));
    let lost = active_watermark(3, 7, Some((3, 7, true)));
    let next = active_watermark(3, 7, Some((3, 8, false)));
    assert(live && !lost && !next && (actual <==> watermark == Some((generation, fence, false)))); // checks active_watermark_rule with check_active_watermark in recovery_observation_boundaries
}

pub fn check_active_entry(conversation: &str, generation: u64, fence: u64, entry: Option<(&str, u64, u64, bool, bool)>) {
    let actual = active_entry(conversation, generation, fence, entry);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let live = active_entry("a", 3, 7, Some(("a", 3, 7, true, false)));
    let done = active_entry("a", 3, 7, Some(("a", 3, 7, true, true)));
    let other = active_entry("a", 3, 7, Some(("b", 3, 7, true, false)));
    assert(live && !done && !other && (actual <==> entry is Some && entry->Some_0.3 && !entry->Some_0.4 && entry->Some_0.1 == generation && entry->Some_0.2 == fence && conversation@ == entry->Some_0.0@)); // checks active_entry_rule with check_active_entry in recovery_observation_boundaries
}
}
