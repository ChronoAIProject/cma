verus! {

pub open spec fn conflict_count(before: u64, occurred: bool) -> int {
    if occurred && before < u64::MAX { before as int + 1 } else { before as int }
}

pub open spec fn checkpoint_step_rule<E>(
    before: &CheckpointConflicts, after: &CheckpointConflicts,
    outcome: Result<(), CheckpointFailure<E>>, result: Result<(), E>,
) -> bool {
    &&& (result matches Err(error) ==> outcome == Err(CheckpointFailure::Stop(error)))
    &&& (result.is_ok() <==> !(outcome matches Err(CheckpointFailure::Stop(_))))
    &&& after.attempts_exhausted as int == conflict_count(
        before.attempts_exhausted, outcome == Err(CheckpointFailure::Conflict(CheckpointConflict::AttemptsExhausted)))
    &&& after.identity_mismatch as int == conflict_count(
        before.identity_mismatch, outcome == Err(CheckpointFailure::Conflict(CheckpointConflict::IdentityMismatch)))
    &&& after.state_write_miss as int == conflict_count(
        before.state_write_miss, outcome == Err(CheckpointFailure::Conflict(CheckpointConflict::StateWriteMiss)))
}
}
