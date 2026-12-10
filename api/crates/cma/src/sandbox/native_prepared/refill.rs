//! Local consumption wakes refill; periodic discovery still recovers lost hints.
use tokio::sync::{watch, Notify};
use tokio::task::{Id, JoinError, JoinSet};
use tokio::time::Interval;

pub(super) enum Wake {
    Stop,
    Finished(Result<(Id, ()), JoinError>),
    Refill,
}

pub(super) async fn next(
    shutdown: &mut watch::Receiver<bool>,
    jobs: &mut JoinSet<()>,
    ticker: &mut Interval,
    consumed: &Notify,
) -> Wake {
    tokio::select! {
        biased;
        _ = shutdown.changed() => Wake::Stop,
        Some(completed) = jobs.join_next_with_id(), if !jobs.is_empty() => Wake::Finished(completed),
        () = changed(ticker, consumed) => Wake::Refill,
    }
}

async fn changed(ticker: &mut Interval, consumed: &Notify) {
    tokio::select! {
        _ = ticker.tick() => {},
        _ = consumed.notified() => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;
    use std::time::Duration;
    use tokio::time::{Instant, MissedTickBehavior};

    #[tokio::test(start_paused = true)]
    async fn consumption_refills_before_recovery_tick_and_coalesces() {
        let now = Instant::now();
        let mut ticker =
            tokio::time::interval_at(now + Duration::from_secs(2), Duration::from_secs(2));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let consumed = Notify::new();
        assert!(changed(&mut ticker, &consumed).now_or_never().is_none());
        consumed.notify_one();
        consumed.notify_one();
        changed(&mut ticker, &consumed).await;
        assert_eq!(Instant::now(), now);
        assert!(changed(&mut ticker, &consumed).now_or_never().is_none());
        changed(&mut ticker, &consumed).await;
        assert_eq!(Instant::now() - now, Duration::from_secs(2));
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_worker_observes_consumption_without_losing_timer_fallback() {
        let mut ticker = tokio::time::interval(Duration::from_secs(2));
        let consumed = Notify::new();
        // Startup discovery remains immediate even before any admission.
        changed(&mut ticker, &consumed).await;
        let now = Instant::now();
        let wait = changed(&mut ticker, &consumed);
        tokio::pin!(wait);
        assert!(wait.as_mut().now_or_never().is_none());
        consumed.notify_one();
        wait.await;
        assert_eq!(Instant::now(), now);
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_wins_a_pending_refill_before_the_worker_joins_children() {
        let (stop, mut shutdown) = watch::channel(false);
        let consumed = Notify::new();
        let mut ticker = tokio::time::interval(Duration::from_secs(2));
        let mut jobs = JoinSet::new();
        let (done, child) = tokio::sync::oneshot::channel::<()>();
        let (started, running) = tokio::sync::oneshot::channel();
        jobs.spawn(async move {
            let _done = done;
            started.send(()).unwrap();
            std::future::pending().await
        });
        running.await.unwrap();
        consumed.notify_one();
        stop.send_replace(true);

        assert!(matches!(
            next(&mut shutdown, &mut jobs, &mut ticker, &consumed).await,
            Wake::Stop
        ));
        jobs.shutdown().await;
        assert!(child.await.is_err());
    }
}
