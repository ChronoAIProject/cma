verus! {

pub open spec fn event_after_rule(sequence: u64, after: u64, result: bool) -> bool {
    result == (after < sequence)
}

pub open spec fn event_sequence_rule(count: u64, result: Result<u64, SandboxStoreError>) -> bool {
    match result {
        Ok(seq) => seq as int == count as int + 1,
        Err(error) => count == u64::MAX && error == SandboxStoreError::SequenceConflict,
    }
}


pub open spec fn sandbox_event_append_rule(
    parent_exists: bool, count: Option<u64>, result: Result<u64, SandboxStoreError>,
) -> bool {
    let can_advance = count is Some && count->0 < u64::MAX;
    &&& (result == Err(SandboxStoreError::NotFound) <==> !parent_exists)
    &&& (result == Err(SandboxStoreError::SequenceConflict) <==> parent_exists && !can_advance)
    &&& (result is Ok <==> parent_exists && can_advance)
    &&& result is Ok ==> result->Ok_0 as int == count->0 as int + 1
}

pub open spec fn retained_entry_rule(
    stream: RetainedStream, index: Option<u64>, sequence: u64, parent: &str, stored: &str,
    result: Result<(), HistoryFault>,
) -> bool {
    let position = index is Some && index->0 as int + 1 == sequence as int;
    let foreign = stored@ != parent@;
    let wrong_parent = foreign && (position || stream is AgentReconciliation);
    &&& (result == Ok(()) <==> position && !foreign)
    &&& (result == Err(HistoryFault::Sequence) <==> !position && !wrong_parent)
    &&& (result == Err(HistoryFault::ForeignAgent) <==> wrong_parent && !(stream is SandboxMaintenance))
    &&& (result == Err(HistoryFault::ForeignSandbox) <==> wrong_parent && stream is SandboxMaintenance)
}

pub open spec fn history_fault_error_rule(fault: HistoryFault, result: SandboxStoreError) -> bool {
    match (fault, result) {
        (HistoryFault::Sequence, SandboxStoreError::SequenceConflict) => true,
        (HistoryFault::ForeignAgent, SandboxStoreError::Corrupt(message)) =>
            message@ == "stored Agent log disagrees with its Agent"@,
        (HistoryFault::ForeignSandbox, SandboxStoreError::Corrupt(message)) =>
            message@ == "stored Sandbox event disagrees with its Sandbox"@,
        _ => false,
    }
}

}
