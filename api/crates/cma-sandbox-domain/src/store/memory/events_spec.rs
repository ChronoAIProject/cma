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

}
