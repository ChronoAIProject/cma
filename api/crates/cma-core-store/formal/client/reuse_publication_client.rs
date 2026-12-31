use cma_core_store::agent_admission::reuse_publication::rules::*;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use vstd::prelude::*;

verus! {

fn a_reuse_writes_at_most_one_entry(before: i64)
    requires before < i64::MAX - 1,
{
    let none = reuse_entries_fit(before, before);
    let one = reuse_entries_fit(before, before + 1);
    let two = reuse_entries_fit(before, before + 2);
    let widest = reuse_entries_fit(i64::MIN, i64::MAX);
    assert(none && one && !two && !widest); // checks reuse_entry_count_rule with reuse_publication_client::a_reuse_writes_at_most_one_entry in agent_reuse_publication::a_reuse_names_at_most_one_entry
}

fn only_the_queued_message_belongs_to_a_reuse() {
    let queued = entry_queues_message(Some(MessageChange { state: FirstMessageDelivery::Queued, recovery: 0 }));
    let recovered = entry_queues_message(Some(MessageChange { state: FirstMessageDelivery::Queued, recovery: 1 }));
    let failed = entry_queues_message(Some(MessageChange { state: FirstMessageDelivery::Failed, recovery: 0 }));
    let other = entry_queues_message(None);
    assert(queued && !recovered && !failed && !other); // checks reuse_entry_rule with reuse_publication_client::only_the_queued_message_belongs_to_a_reuse in agent_reuse_publication::only_the_queued_first_message_is_a_reuse
}

} // verus!
