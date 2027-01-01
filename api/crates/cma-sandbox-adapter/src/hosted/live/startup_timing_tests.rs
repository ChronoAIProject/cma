use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing_subscriber::{layer::Context, prelude::*, Layer};


#[derive(Clone, Debug, Default)]
pub(in crate::hosted::live) struct Record {
    pub fields: BTreeMap<String, String>,
    pub contextual: bool,
    pub has_parent: bool,
}

impl Visit for Record {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.fields
            .insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.fields.insert(field.name().into(), value.into());
    }
}

#[derive(Clone, Default)]
pub(in crate::hosted::live) struct Capture(Arc<Mutex<Vec<Record>>>);

impl<S: tracing::Subscriber> Layer<S> for Capture {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let mut record = Record {
            contextual: event.is_contextual(),
            has_parent: event.parent().is_some(),
            ..Record::default()
        };
        event.record(&mut record);
        if record.fields.contains_key("attempt_id") {
            self.0.lock().unwrap().push(record);
        }
    }
}

impl Capture {
    pub fn subscriber(&self) -> impl tracing::Subscriber + Send + Sync + 'static {
        tracing_subscriber::registry().with(self.clone())
    }

    pub fn records(&self) -> Vec<Record> {
        self.0.lock().unwrap().clone()
    }

    pub fn subphases(&self) -> Vec<Record> {
        self.records()
            .into_iter()
            .filter(|row| {
                row.fields.get("phase").map(String::as_str) == Some("protocol_session_subphase")
            })
            .collect()
    }
}
