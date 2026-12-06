use super::*;
use metrics::{
    Counter, Gauge, GaugeFn, Histogram, Key, KeyName, Metadata, Recorder, SharedString, Unit,
};

#[derive(Clone, Default)]
pub(super) struct RequestMetrics(Arc<StdMutex<Occupancy>>);

#[derive(Default)]
struct Occupancy {
    used: usize,
    peak: usize,
    grants: Vec<Instant>,
}

impl RequestMetrics {
    pub(super) fn record<T>(&self, run: impl FnOnce() -> T) -> T {
        metrics::with_local_recorder(self, run)
    }

    pub(super) async fn measure<F: Future>(&self, future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        poll_fn(|cx| self.record(|| future.as_mut().poll(cx))).await
    }

    pub(super) fn grants(&self) -> Vec<Instant> {
        self.0.lock().unwrap().grants.clone()
    }

    pub(super) fn peak(&self) -> usize {
        self.0.lock().unwrap().peak
    }
}

impl GaugeFn for RequestMetrics {
    fn increment(&self, _: f64) {
        unreachable!("request occupancy is an absolute gauge")
    }
    fn decrement(&self, _: f64) {
        unreachable!("request occupancy is an absolute gauge")
    }
    fn set(&self, value: f64) {
        let used = value as usize;
        assert!(used <= REQUEST_LIMIT);
        let mut occupancy = self.0.lock().unwrap();
        if used > occupancy.used && OWNERSHIP_PROBE.try_with(|_| ()).is_ok() {
            occupancy.grants.push(Instant::now());
        }
        occupancy.used = used;
        occupancy.peak = occupancy.peak.max(used);
    }
}

impl Recorder for RequestMetrics {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {}
    fn register_counter(&self, _: &Key, _: &Metadata<'_>) -> Counter {
        Counter::noop()
    }
    fn register_histogram(&self, _: &Key, _: &Metadata<'_>) -> Histogram {
        Histogram::noop()
    }
    fn register_gauge(&self, key: &Key, _: &Metadata<'_>) -> Gauge {
        if key.name() == "cma_adapter_runtime_permits_in_use"
            && key
                .labels()
                .any(|label| label.key() == "kind" && label.value() == "request")
        {
            Gauge::from_arc(Arc::new(self.clone()))
        } else {
            Gauge::noop()
        }
    }
}
