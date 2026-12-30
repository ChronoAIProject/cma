use layer2_core::sandbox::channel_usage::{
    channel_detached_time, channel_next_revision, ChannelBindingReference, ChannelUsageChange,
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

}
