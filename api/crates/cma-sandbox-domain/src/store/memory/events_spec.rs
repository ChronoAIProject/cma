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

}
