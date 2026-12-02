use std::{future::Future, sync::Mutex, time::Duration};
use tokio::time::{self, Instant};

const CHECK_BUDGET: Duration = Duration::from_secs(2);
const CHECK_INTERVAL: Duration = Duration::from_secs(1);
const MAX_SAMPLE_AGE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Default)]
enum Sample {
    #[default]
    NotRequired,
    Pending,
    Available(Instant),
    Failed(&'static str),
}

impl Sample {
    fn outcome(self) -> &'static str {
        match self {
            Self::NotRequired | Self::Pending => "pending",
            Self::Available(_) => "available",
            Self::Failed(reason) => reason,
        }
    }
}

#[derive(Default)]
pub(super) struct PersistentStore {
    sample: Mutex<Sample>,
}

impl PersistentStore {
    pub(super) fn require(&self) {
        self.update(Sample::Pending);
    }

    pub(super) fn ready(&self) -> bool {
        match *self.sample.lock().expect("persistent store sample lock") {
            Sample::NotRequired => true,
            Sample::Available(at) => at.elapsed() < MAX_SAMPLE_AGE,
            Sample::Pending | Sample::Failed(_) => false,
        }
    }

    pub(super) async fn monitor<F, E>(&self, mut check: impl FnMut() -> F)
    where
        F: Future<Output = Result<(), E>>,
    {
        loop {
            let sample = match time::timeout(CHECK_BUDGET, check()).await {
                Ok(Ok(())) => Sample::Available(Instant::now()),
                Ok(Err(_)) => Sample::Failed("unavailable"),
                Err(_) => Sample::Failed("deadline"),
            };
            if self.update(sample).outcome() != sample.outcome() {
                tracing::info!(
                    outcome = sample.outcome(),
                    "persistent store readiness changed"
                );
            }
            time::sleep(CHECK_INTERVAL).await;
        }
    }

    fn update(&self, sample: Sample) -> Sample {
        std::mem::replace(
            &mut *self.sample.lock().expect("persistent store sample lock"),
            sample,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::readiness::Readiness;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
        Router,
    };
    use tower::ServiceExt;

    async fn status(router: &Router, path: &str) -> StatusCode {
        router
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test(start_paused = true)]
    async fn failed_and_hung_checks_gate_readiness_until_a_fresh_success() {
        let readiness = Readiness::initialized();
        let store = &readiness.inner.persistent_store;
        store.require();
        let router = crate::probe_router(readiness.clone());
        assert_eq!(status(&router, "/readyz").await, 503);
        assert_eq!(status(&router, "/v1/healthz").await, 200);

        let (started, mut attempts) = tokio::sync::mpsc::unbounded_channel();
        let monitor = tokio::spawn({
            let readiness = readiness.clone();
            async move {
                let mut attempt = 0;
                readiness
                    .inner
                    .persistent_store
                    .monitor(|| {
                        attempt += 1;
                        let current = attempt;
                        started.send(current).unwrap();
                        async move {
                            match current {
                                1 => Err(()),
                                3 => std::future::pending().await,
                                _ => Ok(()),
                            }
                        }
                    })
                    .await;
            }
        });
        assert_eq!(attempts.recv().await, Some(1));
        assert_eq!(store.sample.lock().unwrap().outcome(), "unavailable");
        assert_eq!(readiness.report().reasons, ["persistent_store_unavailable"]);
        assert_eq!(status(&router, "/v1/readyz").await, 503);
        assert_eq!(attempts.recv().await, Some(2));
        assert_eq!(status(&router, "/readyz").await, 200);
        assert_eq!(attempts.recv().await, Some(3));
        assert_eq!(status(&router, "/readyz").await, 200);

        time::advance(CHECK_BUDGET).await;
        tokio::task::yield_now().await;
        assert_eq!(store.sample.lock().unwrap().outcome(), "deadline");
        assert_eq!(status(&router, "/readyz").await, 503);
        assert_eq!(status(&router, "/healthz").await, 200);

        assert_eq!(attempts.recv().await, Some(4));
        assert_eq!(status(&router, "/readyz").await, 200);
        readiness.start_draining();
        assert_eq!(readiness.report().reasons, ["draining"]);
        monitor.abort();
        assert!(monitor.await.unwrap_err().is_cancelled());
    }

    #[tokio::test(start_paused = true)]
    async fn the_last_success_expires_even_without_another_completed_check() {
        let readiness = Readiness::initialized();
        let store = &readiness.inner.persistent_store;
        store.require();
        store.update(Sample::Available(Instant::now()));
        let router = crate::probe_router(readiness.clone());
        time::advance(MAX_SAMPLE_AGE - Duration::from_millis(1)).await;
        assert_eq!(status(&router, "/readyz").await, 200);
        time::advance(Duration::from_millis(1)).await;
        assert_eq!(status(&router, "/readyz").await, 503);
        assert_eq!(readiness.report().reasons, ["persistent_store_unavailable"]);
        assert_eq!(status(&router, "/healthz").await, 200);
        store.update(Sample::Available(Instant::now()));
        assert_eq!(status(&router, "/readyz").await, 200);
    }
}
