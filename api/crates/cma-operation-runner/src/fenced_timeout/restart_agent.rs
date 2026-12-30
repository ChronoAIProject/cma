use super::restart_agent_rules::RestartTimer;
use super::wall_budget_open;

// formal: blocked — A SystemTime read supplies the actual clock. restart_timer selects whether a fresh observation is needed. wall_budget_open compares it with the original cutoff. | fenced_timeout::restart_agent::restart_timeout_reads_the_clock_only_for_the_open_timer
pub fn restart_timeout_reached<E>(
    timer: RestartTimer,
    cutoff_ms: i64,
    current_time_ms: impl FnOnce() -> Result<i64, E>,
) -> Result<bool, E> {
    match timer {
        RestartTimer::ExecutionCutoff { .. } => Ok(true),
        RestartTimer::OpenTimeout => Ok(!wall_budget_open(current_time_ms()?, cutoff_ms)),
    }
}
