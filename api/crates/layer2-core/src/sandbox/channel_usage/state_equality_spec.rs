use super::ownership_rules::same_channel_binding;

verus! {

pub open spec fn channel_optional_stamp(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(stamp) => Some(stamp@),
        None => None,
    }
}

pub open spec fn exact_channel_timestamp_rule(left: Option<&str>, right: Option<&str>, result: bool) -> bool {
    result == (channel_optional_stamp(left) == channel_optional_stamp(right))
}

pub open spec fn same_channel_entry(left: &ChannelActiveEntry, right: &ChannelActiveEntry) -> bool {
    &&& same_channel_binding(left.reference, right.reference)
    &&& (left.attached_at@, channel_optional_stamp(left.first_used_at), channel_optional_stamp(left.last_used_at))
        == (right.attached_at@, channel_optional_stamp(right.first_used_at), channel_optional_stamp(right.last_used_at))
}

pub open spec fn exact_active_channel_rule(left: &ChannelActiveEntry, right: &ChannelActiveEntry, result: bool) -> bool {
    result == same_channel_entry(left, right)
}

pub open spec fn same_channel_header(left: ChannelStateFields, right: ChannelStateFields) -> bool {
    (left.schema_version, left.revision, channel_optional_stamp(left.first_used_at), channel_optional_stamp(left.last_used_at), channel_optional_stamp(left.last_changed_at))
        == (right.schema_version, right.revision, channel_optional_stamp(right.first_used_at), channel_optional_stamp(right.last_used_at), channel_optional_stamp(right.last_changed_at))
}

pub open spec fn exact_channel_state_fields_rule(left: ChannelStateFields, right: ChannelStateFields, result: bool) -> bool {
    result == (same_channel_header(left, right) && left.active@.len() == right.active@.len()
        && forall |i: int| 0 <= i < left.active@.len() ==> same_channel_entry(#[trigger] &left.active@[i], &right.active@[i]))
}

pub open spec fn exact_channel_event_fields_rule(
    left: ChannelEventFields, right: ChannelEventFields, result: bool,
) -> bool {
    let same_predecessor = match (left.predecessor, right.predecessor) {
        (Some(a), Some(b)) => same_channel_binding(a, b),
        (None, None) => true,
        _ => false,
    };
    result == ((left.operation@, left.fingerprint@, left.at@, channel_optional_stamp(left.detached_at))
        == (right.operation@, right.fingerprint@, right.at@, channel_optional_stamp(right.detached_at))
        && same_predecessor)
}

}
