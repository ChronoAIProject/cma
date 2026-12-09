use metrics_exporter_prometheus::{PrometheusBuilder, PrometheusRecorder};
use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex},
};
use tracing::{
    field::{Field, Visit},
    Event, Subscriber,
};
use tracing_subscriber::{layer::Context, prelude::*, Layer};

#[derive(Clone, Debug)]
pub(crate) struct Record {
    pub target: String,
    pub level: tracing::Level,
    pub fields: BTreeMap<String, serde_json::Value>,
}
impl Visit for Record {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.fields
            .insert(field.name().into(), format!("{value:?}").into());
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.fields.insert(field.name().into(), value.into());
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.fields.insert(field.name().into(), value.into());
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.fields.insert(field.name().into(), value.into());
    }
}
#[derive(Clone, Default)]
struct Events(Arc<Mutex<Vec<Record>>>);
impl<S: Subscriber> Layer<S> for Events {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut record = Record {
            target: event.metadata().target().into(),
            level: *event.metadata().level(),
            fields: BTreeMap::new(),
        };
        event.record(&mut record);
        self.0.lock().unwrap().push(record);
    }
}
pub(crate) struct Capture {
    recorder: PrometheusRecorder,
    events: Events,
    dispatch: tracing::Dispatch,
}
impl Capture {
    pub fn new() -> Self {
        let events = Events::default();
        Self {
            recorder: PrometheusBuilder::new()
                .set_buckets(&[0.1, 1., 10.])
                .unwrap()
                .build_recorder(),
            dispatch: tracing::Dispatch::new(tracing_subscriber::registry().with(events.clone())),
            events,
        }
    }
    pub fn within<T>(&self, f: impl FnOnce() -> T) -> T {
        tracing::dispatcher::with_default(&self.dispatch, || {
            metrics::with_local_recorder(&self.recorder, f)
        })
    }
    pub async fn run<F: Future>(&self, future: F) -> F::Output {
        struct Scoped<'a, F> {
            capture: &'a Capture,
            future: Option<std::pin::Pin<Box<F>>>,
        }
        impl<F: Future> Future for Scoped<'_, F> {
            type Output = F::Output;
            fn poll(
                self: std::pin::Pin<&mut Self>,
                cx: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Self::Output> {
                let this = self.get_mut();
                this.capture
                    .within(|| this.future.as_mut().unwrap().as_mut().poll(cx))
            }
        }
        impl<F> Drop for Scoped<'_, F> {
            fn drop(&mut self) {
                self.capture.within(|| drop(self.future.take()));
            }
        }
        Scoped {
            capture: self,
            future: Some(Box::pin(future)),
        }
        .await
    }
    pub fn events(&self, message: &str) -> Vec<Record> {
        self.events
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|event| {
                event
                    .fields
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    == Some(message)
            })
            .cloned()
            .collect()
    }
    pub fn scrape(&self) -> String {
        self.recorder.handle().render()
    }
    pub fn sample(&self, name: &str, labels: &[(&str, &str)]) -> f64 {
        sample(&self.scrape(), name, labels)
    }
}
pub(crate) fn sample(scrape: &str, name: &str, labels: &[(&str, &str)]) -> f64 {
    let expected: BTreeMap<_, _> = labels.iter().copied().collect();
    scrape
        .lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| {
            let (key, value) = line.split_once(' ')?;
            let (metric, actual) = match key.split_once('{') {
                Some((metric, labels)) => (
                    metric,
                    labels
                        .trim_end_matches('}')
                        .split(',')
                        .filter_map(|label| label.split_once('='))
                        .map(|(k, v)| (k, v.trim_matches('"')))
                        .collect(),
                ),
                None => (key, BTreeMap::new()),
            };
            (metric == name && actual == expected).then(|| value.parse::<f64>().unwrap())
        })
        .unwrap_or(0.)
}
