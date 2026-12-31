//! The platform spend phase of the reconciliation sweep (contract §5.3): every
//! replica re-evaluates time-driven transitions each sweep, and a spend stop
//! drives the platform pause of quiet Sandboxes.

use std::{sync::Mutex, time::SystemTime};

use layer2_core::budget::BudgetError;

use super::reconciliation_platform_rules::{
    platform_spend_evaluation, platform_spend_probe, SpendCompletion, SpendProbe,
};

/// Evaluate the current period and report whether `SpendStop` is in force.
/// Return no value when platform policy is disabled.
#[async_trait::async_trait]
pub trait PlatformSpendSweep: Send + Sync {
    async fn evaluate_platform_spend(&self, now: u64) -> Result<Option<bool>, BudgetError>;
}

#[derive(Default)]
pub struct PlatformSpendSchedule(Mutex<Option<(SystemTime, bool)>>);

impl PlatformSpendSchedule {
    /// A failed evaluation keeps the last known hint and retries on the next call.
    /// Maintenance admission checks actual stop authority in its transaction.
    // formal: blocked — The lock, clock and awaited evaluation supply observations to platform_spend_probe and platform_spend_evaluation. | reconciliation_platform::records_exact_calls_and_retries_a_failed_evaluation
    pub async fn stop(&self, sweep: Option<&dyn PlatformSpendSweep>, now: SystemTime) -> bool {
        let Some(sweep) = sweep else {
            return false;
        };
        let last = *self.0.lock().expect("platform spend schedule poisoned");
        let previous = last.map(|(at, stop)| {
            let elapsed = now
                .duration_since(at)
                .ok()
                .map(|elapsed| elapsed.as_nanos());
            (stop, elapsed)
        });
        match platform_spend_probe(previous) {
            SpendProbe::Cached(stop) => return stop,
            SpendProbe::Evaluate => {}
        }
        let seconds = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let observed = sweep.evaluate_platform_spend(seconds).await;
        match platform_spend_evaluation(last.map(|(_, stop)| stop), observed) {
            SpendCompletion::Record(stop) => {
                *self.0.lock().expect("platform spend schedule poisoned") = Some((now, stop));
                stop
            }
            SpendCompletion::Retry { stop, error } => {
                tracing::warn!(parent: None, phase = "platform_spend", error = %error,
                    "platform spend evaluation failed");
                stop
            }
        }
    }
}
