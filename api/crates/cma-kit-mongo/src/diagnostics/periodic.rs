//! Flush even when no commands finish, so an active stall is observable.
use std::{sync::Arc, time::Duration};
use tokio::{task::JoinHandle, time::MissedTickBehavior};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("periodic_spec.rs");

/// Schedule a flush for each live owner at ten-second intervals.
// formal: blocked — Use Tokio's runtime, interval and weak owner and apply periodic_flush_seconds before waiting. | diagnostic_totals::periodic_diagnostics_skips_initial_and_missed_ticks
pub fn start_periodic_diagnostics<T: Send + Sync + 'static>(
    state: &Arc<T>,
    mut flush: impl FnMut(Arc<T>) + Send + 'static,
) -> Option<JoinHandle<()>> {
    let runtime = tokio::runtime::Handle::try_current().ok()?;
    let weak = Arc::downgrade(state);
    Some(runtime.spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(periodic_flush_seconds()));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let Some(shared) = weak.upgrade() else {
                break;
            };
            flush(shared);
        }
    }))
}

/// The diagnostic heartbeat refreshes once every ten seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures periodic_flush_interval_rule(seconds)))]
pub fn periodic_flush_seconds() -> u64 {
    10
}
