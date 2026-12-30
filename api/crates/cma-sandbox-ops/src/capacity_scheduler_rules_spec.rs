verus! {
pub open spec fn capacity_recovery_lane_rule(expired: bool, result: (RecoveryLane, usize, bool)) -> bool {
    result.1 == (if expired { 1usize } else { 0usize })
        && result.2 != expired
        && (result.0 is ExpiredLease) == expired
}
pub open spec fn capacity_sweep_action_rule(installed: bool, queued: usize, result: CapacitySweepAction) -> bool {
    match result {
        CapacitySweepAction::WaitForSchema => !installed,
        CapacitySweepAction::Discover => installed && queued == 0,
        CapacitySweepAction::Drain => installed && queued > 0,
    }
}
pub open spec fn capacity_recovery_page_rule(count: usize, result: bool) -> bool {
    result == (count <= 32)
}
pub open spec fn capacity_recovery_claims_rule(queued: usize, result: usize) -> bool {
    &&& result <= queued
    &&& result <= 2
    &&& (result == queued || result == 2)
}
pub open spec fn recorded_capacity_completion_rule(recorded: Option<bool>, result: bool) -> bool {
    result == (recorded == Some(true))
}
pub open spec fn capacity_recovery_counts_rule(outcome: Result<bool, ()>, result: (usize, usize)) -> bool {
    result.0 == (if outcome == Ok(true) { 1usize } else { 0usize })
        && result.1 == (if outcome.is_err() { 1usize } else { 0usize })
}
}
