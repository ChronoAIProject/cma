//! Renew the same durable Agent lifecycle lease while provisioning is active.

use std::{future::Future, time::Duration};

use tokio::time::{timeout, Instant, MissedTickBehavior};

const RENEWAL_LIMIT: Duration = Duration::from_secs(2);

// formal: blocked — Renew before polling work, keep the original heartbeat and prefer a renewal refusal when both futures complete. | Tokio clock, timeout and original MongoDB renewal | lifecycle_readiness::worker_renewal_precedes_work_and_wins_simultaneous_loss
pub async fn run_with_lifecycle_renewal<T, E, Renew, Work>(
    heartbeat: Duration,
    mut renew: impl FnMut() -> Renew,
    timed_out: impl Fn() -> E,
    work: Work,
) -> Result<T, E>
where
    Renew: Future<Output = Result<(), E>>,
    Work: Future<Output = T>,
{
    timeout(RENEWAL_LIMIT, renew())
        .await
        .map_err(|_| timed_out())??;
    let renewal = async {
        let start = Instant::now() + heartbeat;
        let mut ticks = tokio::time::interval_at(start, heartbeat);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            ticks.tick().await;
            match timeout(RENEWAL_LIMIT, renew()).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => break error,
                Err(_) => break timed_out(),
            }
        }
    };
    tokio::select! {
        biased;
        error = renewal => Err(error),
        result = work => Ok(result),
    }
}
