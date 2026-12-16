//! Give load balancers a short window to remove a still-healthy endpoint.
use super::{DrainCause, Duration, Gate, Instant, Service};
use std::sync::atomic::Ordering;

pub(super) const PROPAGATION: Duration = Duration::from_secs(1);

// A signed request can disconnect during propagation. Its cancellation must
// still wake the process owner and prevent a replacement generation opening.
struct CloseOnDrop<'a>(&'a Gate);

impl Drop for CloseOnDrop<'_> {
    fn drop(&mut self) {
        self.0.close_for(DrainCause::PreStop);
    }
}

impl Gate {
    // Only the authenticated process drain calls this entry point.
    pub(in crate::startup::recovery) async fn drain(&self) -> Result<(), String> {
        let close = CloseOnDrop(self);
        let until = {
            let mut state = self.state.lock().unwrap();
            match &mut *state {
                Service::Serving(generation, announced)
                    if generation.ready_observed.load(Ordering::Relaxed)
                        && generation.available() =>
                {
                    Some(*announced.get_or_insert_with(Instant::now) + PROPAGATION)
                }
                _ => {
                    self.close_locked(&mut state, DrainCause::PreStop);
                    None
                }
            }
        };
        if let Some(until) = until {
            tokio::select! {
                () = self.stopped() => (),
                () = tokio::time::sleep_until(until) => (),
            }
        }
        drop(close);
        let deadline = self.stop_deadline().expect("process drain is latched");
        let mut done = self.done.subscribe();
        let confirmed = async {
            done.wait_for(Option::is_some)
                .await
                .is_ok_and(|result| *result == Some(true))
        };
        if matches!(tokio::time::timeout_at(deadline, confirmed).await, Ok(true)) {
            Ok(())
        } else {
            Err("Agent Manager shutdown did not confirm drain".into())
        }
    }
}

#[cfg(test)]
mod tests;
