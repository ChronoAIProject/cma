verus! {

pub open spec fn active_channel_timeline_rule(times: ActiveChannelTimes, result: bool) -> bool {
    let attached_inside = match (times.creation, times.attached, times.changed) {
        (Some(created), Some(attached), Some(changed)) => created <= attached <= changed,
        _ => false,
    };
    let retained_usage = match (times.first, times.last) {
        (None, None) => true,
        (Some(Some(first)), Some(Some(last))) =>
            match (times.attached, times.changed, times.aggregate_first, times.aggregate_last) {
                (Some(attached), Some(changed), Some(begin), Some(end)) =>
                    attached <= first <= last <= changed && begin <= first && last <= end,
                _ => false,
            },
        _ => false,
    };
    result == (attached_inside && retained_usage)
}

pub open spec fn active_channel_id_absent_rule(prior: Seq<&str>, id: &str, result: bool) -> bool {
    result == (forall |i: int| 0 <= i < prior.len() ==> (#[trigger] prior[i])@ != id@)
}

pub open spec fn same_channel_partition(
    left: ChannelBindingIdentity, right: ChannelBindingIdentity,
) -> bool {
    (left.bridge@, left.partition@) == (right.bridge@, right.partition@)
}

pub open spec fn channel_insertion_rule(
    active: Seq<ChannelBindingIdentity>, incoming: ChannelBindingIdentity, result: ChannelInsertion,
) -> bool {
    match result {
        ChannelInsertion::Full => active.len() >= MAX_ACTIVE_CHANNEL_BINDINGS,
        ChannelInsertion::Occupied => active.len() < MAX_ACTIVE_CHANNEL_BINDINGS
            && exists |i: int| 0 <= i < active.len() && same_channel_partition(#[trigger] active[i], incoming),
        ChannelInsertion::Available => active.len() < MAX_ACTIVE_CHANNEL_BINDINGS
            && forall |i: int| 0 <= i < active.len() ==> !same_channel_partition(#[trigger] active[i], incoming),
    }
}

}
