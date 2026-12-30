use layer2_core::sandbox::channel_usage::{
    channel_binding_identity, channel_change_reason, channel_detached_time, channel_next_revision,
    same_channel_change, same_channel_reason, ChannelBindingChangeReason,
    ChannelBindingReference, ChannelUsageChange,
};
use vstd::prelude::*;

verus! {

pub fn check_introduced_channel_binding(binding: ChannelBindingReference, old_id: String) {
    let ghost original = binding;
    let replaced = ChannelUsageChange::Replace { before_binding_id: old_id, binding };
    let detached = ChannelUsageChange::Detach { binding_id: "old".to_owned() };
    let introduced = replaced.introduced_binding();
    let absent = detached.introduced_binding();
    assert(introduced is Some && *introduced->Some_0 == original && absent is None); // checks introduced_channel_binding_rule with check_introduced_channel_binding in sandbox::store::memory::agent_admission_tests::channel_usage::channel_event_exposes_exact_introduction_and_detachment
}

pub fn check_channel_detached_time(change: &ChannelUsageChange, at: &str) {
    let actual = channel_detached_time(change, at);
    let detach = ChannelUsageChange::Detach { binding_id: "old".to_owned() };
    let use_ = ChannelUsageChange::Use { binding_id: "old".to_owned() };
    let retained = channel_detached_time(&detach, "timestamp");
    let absent = channel_detached_time(&use_, "timestamp");
    assert(((actual matches Some(stamp) && stamp@ == at@) == (change is Detach || change is Replace))
        && (retained matches Some(stamp) && stamp@ == "timestamp"@)
        && absent is None); // checks channel_detached_time_rule with check_channel_detached_time in sandbox::store::memory::agent_admission_tests::channel_usage::channel_event_exposes_exact_introduction_and_detachment
}

pub fn check_channel_next_revision(revision: u64) {
    let actual = channel_next_revision(revision);
    let first = channel_next_revision(0);
    let last = channel_next_revision(i64::MAX as u64 - 1);
    let overflow = channel_next_revision(i64::MAX as u64);
    assert((actual is Some) == (revision < i64::MAX)
        && (actual matches Some(new) ==> new as int == revision as int + 1)
        && first == Some(1u64) && last == Some(i64::MAX as u64) && overflow is None); // checks channel_next_revision_rule with check_channel_next_revision in sandbox::store::memory::agent_admission_tests::channel_usage::channel_event_exposes_exact_introduction_and_detachment
}

pub fn check_channel_change_reason() {
    let first = ChannelBindingReference {
        binding_id: "first".to_owned(), bridge_id: "bridge".to_owned(),
        partition_id: "partition".to_owned(), generation: 1, previous_binding_id: None,
    };
    let attached = ChannelUsageChange::Attach { binding: first };
    let replaced = ChannelUsageChange::Replace {
        before_binding_id: "first".to_owned(),
        binding: ChannelBindingReference {
            binding_id: "next".to_owned(), bridge_id: "bridge".to_owned(),
            partition_id: "partition".to_owned(), generation: 2, previous_binding_id: Some("first".to_owned()),
        },
    };
    let wrong = ChannelUsageChange::Replace {
        before_binding_id: "other".to_owned(),
        binding: ChannelBindingReference {
            binding_id: "next".to_owned(), bridge_id: "bridge".to_owned(),
            partition_id: "partition".to_owned(), generation: 2, previous_binding_id: Some("first".to_owned()),
        },
    };
    let used = ChannelUsageChange::Use { binding_id: "first".to_owned() };
    let detached = ChannelUsageChange::Detach { binding_id: "first".to_owned() };
    let attach_ok = channel_change_reason(&attached, ChannelBindingChangeReason::Attachment);
    let attach_wrong = channel_change_reason(&attached, ChannelBindingChangeReason::AcceptedCommand);
    let rebind = channel_change_reason(&replaced, ChannelBindingChangeReason::Rebind);
    let crossed = channel_change_reason(&wrong, ChannelBindingChangeReason::Rebind);
    let use_wrong = channel_change_reason(&used, ChannelBindingChangeReason::AdministrativeIntervention);
    let use_ok = channel_change_reason(&used, ChannelBindingChangeReason::AcceptedCommand);
    let detach_wrong = channel_change_reason(&detached, ChannelBindingChangeReason::Attachment);
    let detach_ok = channel_change_reason(&detached, ChannelBindingChangeReason::AdministrativeIntervention);
    assert(attach_ok && !attach_wrong && rebind && !crossed && !use_wrong && use_ok
        && !detach_wrong && detach_ok); // checks channel_change_reason_rule with check_channel_change_reason in sandbox::store::memory::agent_admission_tests::channel_usage::channel_mutation_requires_the_reason_and_exact_replacement_link
}

pub fn check_channel_binding_identity(binding: &ChannelBindingReference) {
    let actual = channel_binding_identity(binding);
    let retained = ChannelBindingReference {
        binding_id: "next".to_owned(), bridge_id: "bridge".to_owned(),
        partition_id: "partition".to_owned(), generation: 2, previous_binding_id: Some("first".to_owned()),
    };
    let simple = ChannelBindingReference {
        binding_id: "first".to_owned(), bridge_id: "bridge".to_owned(),
        partition_id: "partition".to_owned(), generation: 1, previous_binding_id: None,
    };
    let next = channel_binding_identity(&retained);
    let first = channel_binding_identity(&simple);
    proof { reveal_strlit("first"); }
    assert(actual.binding@ == binding.binding_id@ && actual.bridge@ == binding.bridge_id@
        && actual.partition@ == binding.partition_id@ && actual.generation == binding.generation
        && ((actual.previous is None) == (binding.previous_binding_id is None))
        && (next.previous matches Some(id) && id@ == "first"@)
        && first.previous is None); // checks channel_binding_identity_rule with check_channel_binding_identity in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_historical_use_requires_exact_evidence_and_keeps_siblings_active
}

pub fn check_exact_replay_change() {
    let first = ChannelUsageChange::Replace {
        before_binding_id: "before".to_owned(),
        binding: ChannelBindingReference {
            binding_id: "new".to_owned(), bridge_id: "bridge".to_owned(),
            partition_id: "partition".to_owned(), generation: 2, previous_binding_id: Some("before".to_owned()),
        },
    };
    let crossed = ChannelUsageChange::Replace {
        before_binding_id: "other".to_owned(),
        binding: ChannelBindingReference {
            binding_id: "new".to_owned(), bridge_id: "bridge".to_owned(),
            partition_id: "partition".to_owned(), generation: 2, previous_binding_id: Some("before".to_owned()),
        },
    };
    let used = ChannelUsageChange::Use { binding_id: "first".to_owned() };
    let detached = ChannelUsageChange::Detach { binding_id: "first".to_owned() };
    let equal = same_channel_change(&first, &first);
    let wrong_predecessor = same_channel_change(&first, &crossed);
    let wrong_variant = same_channel_change(&used, &detached);
    proof {
        reveal_strlit("before");
        reveal_strlit("other");
    }
    assert(equal && !wrong_predecessor && !wrong_variant); // checks exact_replay_change_rule with check_exact_replay_change in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_historical_use_requires_exact_evidence_and_keeps_siblings_active
}

pub fn check_exact_replay_reason(left: ChannelBindingChangeReason, right: ChannelBindingChangeReason) {
    use ChannelBindingChangeReason::*;
    let actual = same_channel_reason(left, right);
    let retained = same_channel_reason(Rebind, Rebind);
    let changed = same_channel_reason(Rebind, Reset);
    assert(actual == (left == right) && retained && !changed); // checks exact_replay_reason_rule with check_exact_replay_reason in sandbox::store::memory::agent_admission_tests::channel_usage::channel_usage_historical_use_requires_exact_evidence_and_keeps_siblings_active
}

}
