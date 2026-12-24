//! Definitions that move to `cma-platform`.

pub(crate) fn idle_discovery_ticker() -> tokio::time::Interval {
    let period = std::time::Duration::from_secs(5);
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticker
}
