use cma_sandbox_domain::store::{
    check_retained_entry, history_fault_error, next_event_sequence, sandbox_event_sequence, HistoryFault, RetainedStream,
    SandboxStoreError,
};
use vstd::prelude::*;

verus! {

pub fn check_entry_order(
    stream: RetainedStream, index: Option<u64>, sequence: u64, parent: &str, stored: &str,
) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let maintenance = check_retained_entry(RetainedStream::AgentMaintenance, Some(0), 2, "a", "b");
    let recovery = check_retained_entry(RetainedStream::AgentReconciliation, Some(0), 2, "a", "b");
    assert(maintenance == Err(HistoryFault::Sequence) && recovery == Err(HistoryFault::ForeignAgent)); // checks retained_entry_rule with event_sequence_client::check_entry_order in store_cases::retained_history_checks_preserve_refusal_priority
    let foreign = check_retained_entry(RetainedStream::SandboxMaintenance, Some(0), 1, "a", "b");
    let first = check_retained_entry(RetainedStream::AgentMaintenance, Some(0), 1, "a", "a");
    assert(foreign == Err(HistoryFault::ForeignSandbox) && first == Ok(()));
    let result = check_retained_entry(stream, index, sequence, parent, stored);
    assert(result == Ok(()) <==> stored@ == parent@ && index is Some && sequence as int == index->0 as int + 1);
    assert(stream is AgentReconciliation && stored@ != parent@ ==> result == Err(HistoryFault::ForeignAgent));
    assert(result == Err(HistoryFault::Sequence) ==> index is None || sequence as int != index->0 as int + 1);
}

pub fn check_history_fault_error() {
    let conflict = history_fault_error(HistoryFault::Sequence);
    assert(conflict is SequenceConflict);
    let foreign = history_fault_error(HistoryFault::ForeignAgent);
    assert(match foreign { // checks history_fault_error_rule with event_sequence_client::check_history_fault_error in store_cases::retained_history_checks_preserve_refusal_priority
        SandboxStoreError::Corrupt(message) => message@ == "stored Agent log disagrees with its Agent"@,
        _ => false,
    });
    let invalid = history_fault_error(HistoryFault::ForeignSandbox);
    assert(match invalid {
        SandboxStoreError::Corrupt(message) => message@ == "stored Sandbox event disagrees with its Sandbox"@,
        _ => false,
    });
}

pub fn check_event_sequence(count: u64) {
    let first = next_event_sequence(0);
    assert(first == Ok(1)); // checks event_sequence_rule with event_sequence_client::check_event_sequence in store_cases::event_history_keeps_order_and_checks_sequence_bounds
    let last = next_event_sequence(u64::MAX - 1);
    assert(last == Ok(u64::MAX));
    let overflow = next_event_sequence(u64::MAX);
    assert(overflow == Err(SandboxStoreError::SequenceConflict));
    let result = next_event_sequence(count);
    assert(result.is_ok() <==> count < u64::MAX);
}


pub fn check_sandbox_event_append(parent_exists: bool, count: Option<u64>) {
    let absent = sandbox_event_sequence(false, Some(u64::MAX));
    let overflow = sandbox_event_sequence(true, Some(u64::MAX));
    assert(absent == Err(SandboxStoreError::NotFound) && overflow == Err(SandboxStoreError::SequenceConflict)); // checks sandbox_event_append_rule with event_sequence_client::check_sandbox_event_append in store_cases::event_history_keeps_order_and_checks_sequence_bounds
    let unrepresentable = sandbox_event_sequence(true, None);
    let initial = sandbox_event_sequence(true, Some(0));
    assert(unrepresentable == Err(SandboxStoreError::SequenceConflict) && initial == Ok(1));
    let result = sandbox_event_sequence(parent_exists, count);
    assert(result == Err(SandboxStoreError::NotFound) <==> !parent_exists);
    assert(result is Ok <==> parent_exists && count is Some && count->0 < u64::MAX);
    assert(result is Ok ==> result->Ok_0 as int == count->0 as int + 1);
}

}
