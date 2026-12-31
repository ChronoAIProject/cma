use cma_usage::checkpoint_sweep::*;
use vstd::prelude::*;

verus! {

fn check_checkpoint_step(error: u64, before: u64) {
    let mut counts = CheckpointConflicts {
        attempts_exhausted: before, identity_mismatch: 2, state_write_miss: 3,
    };
    let stopped = checkpoint_step(&mut counts, Err(CheckpointFailure::Stop(error)));
    assert(stopped == Err(error)); // checks checkpoint_step_rule as checkpoint_step with check_checkpoint_step in checkpoint_sweep::only_conflicts_advance_the_scan
    assert(counts.attempts_exhausted == before && counts.identity_mismatch == 2 && counts.state_write_miss == 3);
    let next = checkpoint_step::<u64>(&mut counts, Err(CheckpointFailure::Conflict(CheckpointConflict::AttemptsExhausted)));
    assert(next is Ok);
    assert(counts.identity_mismatch == 2 && counts.state_write_miss == 3);
    assert(before < u64::MAX ==> counts.attempts_exhausted as int == before as int + 1);
    assert(before == u64::MAX ==> counts.attempts_exhausted == before);
    let identity = checkpoint_step::<u64>(&mut counts, Err(CheckpointFailure::Conflict(CheckpointConflict::IdentityMismatch)));
    assert(identity is Ok);
    assert(counts.identity_mismatch == 3 && counts.state_write_miss == 3);
    let miss = checkpoint_step::<u64>(&mut counts, Err(CheckpointFailure::Conflict(CheckpointConflict::StateWriteMiss)));
    assert(miss is Ok);
    assert(counts.identity_mismatch == 3 && counts.state_write_miss == 4);
    let unchanged = checkpoint_step::<u64>(&mut counts, Ok(()));
    assert(unchanged is Ok);
    assert(counts.identity_mismatch == 3 && counts.state_write_miss == 4);
}
}
