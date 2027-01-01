verus! {

pub open spec fn can_observe_attachment_rule(generation: u64, fence: u64, result: bool) -> bool {
    result <==> generation > 0 && fence > 0
}

pub open spec fn active_watermark_rule(generation: u64, fence: u64, watermark: Option<(u64, u64, bool)>, result: bool) -> bool {
    result <==> watermark == Some((generation, fence, false))
}

pub open spec fn active_entry_rule(conversation: &str, generation: u64, fence: u64, entry: Option<(&str, u64, u64, bool, bool)>, result: bool) -> bool {
    let exact = entry is Some && entry->Some_0.0@ == conversation@
        && entry->Some_0.1 == generation && entry->Some_0.2 == fence;
    result <==> exact && entry->Some_0.3 && !entry->Some_0.4
}
}
