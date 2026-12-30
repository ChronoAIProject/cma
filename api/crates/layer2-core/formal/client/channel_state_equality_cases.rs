use layer2_core::sandbox::channel_usage::{
    same_active_channel, same_channel_event_fields, same_channel_state, same_optional_stamp,
    ChannelActiveEntry, ChannelEventFields,
    ChannelBindingIdentity, ChannelStateFields,
};
use vstd::prelude::*;

verus! {

pub fn check_exact_channel_timestamp(left: &str, right: &str) {
    let actual = same_optional_stamp(Some(left), Some(right));
    let absent = same_optional_stamp(None, None);
    let provided = same_optional_stamp(Some("time"), None);
    let different = same_optional_stamp(Some("second"), Some("first"));
    assert(actual == (left@ == right@) && absent && !provided && !different); // checks exact_channel_timestamp_rule with check_exact_channel_timestamp in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_history_checks_hidden_lookahead_gaps_and_latest_summary
}

pub fn check_exact_active_channel() {
    let row = ChannelActiveEntry {
        reference: ChannelBindingIdentity {
            binding: "first", bridge: "bridge", partition: "partition", generation: 1, previous: None,
        },
        attached_at: "attached", first_used_at: Some("first"), last_used_at: Some("last"),
    };
    let changed = ChannelActiveEntry { last_used_at: Some("different"), ..row };
    let equal = same_active_channel(&row, &row);
    let refused = same_active_channel(&row, &changed);
    assert(equal && !refused); // checks exact_active_channel_rule with check_exact_active_channel in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_history_checks_hidden_lookahead_gaps_and_latest_summary
}

pub fn check_exact_channel_state_fields() {
    let initial = ChannelActiveEntry {
        reference: ChannelBindingIdentity {
            binding: "first", bridge: "bridge", partition: "partition", generation: 1, previous: None,
        },
        attached_at: "attached", first_used_at: None, last_used_at: None,
    };
    let second = ChannelActiveEntry {
        reference: ChannelBindingIdentity { binding: "second", ..initial.reference },
        ..initial
    };
    let original: &[ChannelActiveEntry] = &[initial, second];
    let reversed: &[ChannelActiveEntry] = &[second, initial];
    let equal_left = ChannelStateFields {
        schema_version: 1, revision: 2, active: original,
        first_used_at: None, last_used_at: None, last_changed_at: Some("time"),
    };
    let equal_right = ChannelStateFields {
        schema_version: 1, revision: 2, active: original,
        first_used_at: None, last_used_at: None, last_changed_at: Some("time"),
    };
    let wrong_order = ChannelStateFields {
        schema_version: 1, revision: 2, active: reversed,
        first_used_at: None, last_used_at: None, last_changed_at: Some("time"),
    };
    let wrong_time = ChannelStateFields {
        schema_version: 1, revision: 2, active: original,
        first_used_at: None, last_used_at: None, last_changed_at: Some("other"),
    };
    proof {
        assert(original@ =~= seq![initial, second]);
        assert(reversed@ =~= seq![second, initial]);
    }
    let exact = same_channel_state(equal_left, equal_right);
    let reordered = same_channel_state(equal_left, wrong_order);
    let changed = same_channel_state(equal_left, wrong_time);
    assert(exact && !reordered && !changed); // checks exact_channel_state_fields_rule with check_exact_channel_state_fields in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_history_checks_hidden_lookahead_gaps_and_latest_summary
}

pub fn check_exact_channel_event_fields() {
    let predecessor = ChannelBindingIdentity {
        binding: "original", bridge: "bridge", partition: "partition", generation: 1, previous: None,
    };
    let kept = ChannelEventFields {
        operation: "operation", fingerprint: "fingerprint", at: "original-time",
        detached_at: Some("original-time"), predecessor: Some(predecessor),
    };
    let identical = ChannelEventFields {
        operation: "operation", fingerprint: "fingerprint", at: "original-time",
        detached_at: Some("original-time"), predecessor: Some(predecessor),
    };
    let later = ChannelEventFields {
        operation: "operation", fingerprint: "fingerprint", at: "later",
        detached_at: Some("original-time"), predecessor: Some(predecessor),
    };
    let foreign = ChannelEventFields {
        operation: "operation", fingerprint: "fingerprint", at: "original-time",
        detached_at: Some("original-time"),
        predecessor: Some(ChannelBindingIdentity { generation: 2, ..predecessor }),
    };
    let equal = same_channel_event_fields(kept, identical);
    let different_time = same_channel_event_fields(ChannelEventFields {
        operation: "operation", fingerprint: "fingerprint", at: "original-time",
        detached_at: Some("original-time"), predecessor: Some(predecessor),
    }, later);
    let changed_predecessor = same_channel_event_fields(ChannelEventFields {
        operation: "operation", fingerprint: "fingerprint", at: "original-time",
        detached_at: Some("original-time"), predecessor: Some(predecessor),
    }, foreign);
    assert(equal && !different_time && !changed_predecessor); // checks exact_channel_event_fields_rule with check_exact_channel_event_fields in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_concurrent_retry_and_later_replay_keep_exact_original_event
}

}
