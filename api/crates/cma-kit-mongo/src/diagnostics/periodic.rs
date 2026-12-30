//! Flush even when no commands finish, so an active stall is observable.
use std::{sync::Arc, time::Duration};
use tokio::{task::JoinHandle, time::MissedTickBehavior};

/// Schedule a flush for each live owner at ten-second intervals.
pub fn start_periodic_diagnostics<T: Send + Sync + 'static>(
    state: &Arc<T>,
    mut flush: impl FnMut(Arc<T>) + Send + 'static,
) -> Option<JoinHandle<()>> {
    let runtime = tokio::runtime::Handle::try_current().ok()?;
    let weak = Arc::downgrade(state);
    Some(runtime.spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(10));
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
