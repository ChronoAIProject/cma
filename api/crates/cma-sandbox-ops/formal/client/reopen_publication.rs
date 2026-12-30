use cma_sandbox_ops::worker::lifecycle::reopen_publication::*;

verus! {
pub fn check_reopen_generation_rule(previous: u64, boot: u64, paused: bool, active: bool, timeout: bool) {
    let restored = reopen_generation(Some(previous), paused, active, timeout, boot);
    assert(restored.is_some() ==> restored.unwrap() > previous && restored.unwrap() >= boot && paused && !active && !timeout);
    let restored = reopen_generation(Some(7), true, false, false, 2);
    assert(restored == Some(8));
    let refused = reopen_generation(Some(7), true, false, true, 2);
    assert(refused.is_none()); // checks reopen_generation_rule with check_reopen_generation_rule in reopen_publication::reopen_generation_rule
}
pub fn check_reopen_sequence_rule(previous: u64, logs: u64) {
    let position = reopen_sequence(previous, logs);
    assert(position.is_some() ==> position.unwrap() as int == previous as int + logs as int);
    let position = reopen_sequence(11, 2);
    assert(position == Some(13));
    let refused = reopen_sequence(u64::MAX, 1);
    assert(refused.is_none()); // checks reopen_sequence_rule with check_reopen_sequence_rule in reopen_publication::reopen_sequence_rule
}
}
