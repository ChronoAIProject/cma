verus! {

pub open spec fn restart_timer_result(remaining_ms: u64, open_timeout_ns: u128, timer: RestartTimer) -> bool {
    match timer {
        RestartTimer::ExecutionCutoff { remaining_ms: selected } =>
            selected == remaining_ms && selected as int * 1_000_000 <= open_timeout_ns as int,
        RestartTimer::OpenTimeout => (open_timeout_ns as int) < remaining_ms as int * 1_000_000,
    }
}

pub open spec fn restart_custody_result(
    loss: CustodyLoss,
    now_ms: i64,
    cutoff_ms: i64,
    action: RestartCustodyAction,
) -> bool {
    match action {
        RestartCustodyAction::Rollback => cutoff_ms <= now_ms,
        RestartCustodyAction::StaleFence => now_ms < cutoff_ms && loss is Withdrawn,
        RestartCustodyAction::Retry => now_ms < cutoff_ms && loss is Expired,
    }
}

}
