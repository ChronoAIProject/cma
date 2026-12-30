use std::sync::{Arc, Mutex};

use metrics::{
    Counter, Gauge, GaugeFn, Histogram, Key, KeyName, Level, Metadata, Recorder, SharedString, Unit,
};

#[derive(Debug, PartialEq)]
pub(super) enum Observation {
    Registered,
    Set(f64),
}

#[derive(Default)]
pub(super) struct SampleRecorder(pub(super) Arc<Mutex<Vec<Observation>>>);

impl GaugeFn for SampleRecorder {
    fn increment(&self, _: f64) {
        panic!("a sample sets the gauge");
    }

    fn decrement(&self, _: f64) {
        panic!("a sample sets the gauge");
    }

    fn set(&self, value: f64) {
        self.0.lock().unwrap().push(Observation::Set(value));
    }
}

impl Recorder for SampleRecorder {
    fn describe_counter(&self, _: KeyName, _: Option<Unit>, _: SharedString) {
        panic!("unexpected counter description during sampling");
    }

    fn describe_gauge(&self, _: KeyName, _: Option<Unit>, _: SharedString) {
        panic!("unexpected gauge description during sampling");
    }

    fn describe_histogram(&self, _: KeyName, _: Option<Unit>, _: SharedString) {
        panic!("unexpected histogram description during sampling");
    }

    fn register_counter(&self, _: &Key, _: &Metadata<'_>) -> Counter {
        panic!("unexpected counter registration during sampling");
    }

    fn register_gauge(&self, key: &Key, metadata: &Metadata<'_>) -> Gauge {
        assert_eq!(key.name(), "cma_telemetry_sample_timestamp_seconds");
        assert_eq!(key.labels().count(), 0);
        assert_eq!(metadata.target(), "cma::telemetry");
        assert_eq!(metadata.module_path(), Some("cma::telemetry"));
        assert_eq!(*metadata.level(), Level::INFO);
        self.0.lock().unwrap().push(Observation::Registered);
        Gauge::from_arc(Arc::new(Self(Arc::clone(&self.0))))
    }

    fn register_histogram(&self, _: &Key, _: &Metadata<'_>) -> Histogram {
        panic!("unexpected histogram registration during sampling");
    }
}
