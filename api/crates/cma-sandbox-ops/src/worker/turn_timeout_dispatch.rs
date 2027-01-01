//! Drive the original turn timeout tick through the application-owned budget.

use std::{future::Future, time::Duration};

use futures_util::future::BoxFuture;
use tokio::{sync::watch, time::MissedTickBehavior};

use super::turn_timeout_rules::{turn_timeout_scan_unavailable, turn_timeout_schedule};

// formal: blocked — Wait on the existing shutdown and Tokio ticker, then run one scoped scan. | tokio::time::interval and watch::Receiver | turn_timeout_schedule | turn_timeout::dispatch_runs_immediately_and_ticks_until_shutdown
pub async fn run_ticks<State>(
    state: &mut State,
    mut shutdown: watch::Receiver<bool>,
    waiting: impl Fn(Duration),
    scan: impl for<'a> Fn(&'a mut State) -> BoxFuture<'a, ()>,
) {
    let schedule = turn_timeout_schedule();
    let mut ticker = tokio::time::interval(Duration::from_secs(schedule.interval_secs));
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        waiting(Duration::from_secs(schedule.activity_wait_secs));
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = ticker.tick() => scan(state).await,
        }
    }
}

// formal: blocked — Await the existing background attempt and record only a scan refusal in metrics. | Future and metrics::counter | turn_timeout_scan_unavailable | turn_timeout::scan_refusal_uses_the_original_result
pub async fn report_scan<Error>(attempt: impl Future<Output = Result<Option<bool>, Error>>) {
    if turn_timeout_scan_unavailable(attempt.await) {
        metrics::counter!("cma_turn_policy_reconciliation_total", "outcome" => "scan_unavailable")
            .increment(1);
    }
}
