use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing_subscriber::{Layer, layer::Context, prelude::*};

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

#[tokio::test]
async fn attachment_correlation_uses_the_actual_task_owner() {
    use super::{attachment_id, current_owner};
    use crate::owner_protocol::{scope, test_support::TestAuthority};

    let first = TestAuthority::new(7);
    let second = TestAuthority::new(8);
    assert!(current_owner().is_none());
    let absent = attachment_id();
    let ids = scope(first.clone(), async {
        assert_eq!(current_owner().as_ref(), Some(&first.owner));
        let first_id = attachment_id();
        let second_id = scope(second.clone(), async {
            assert_eq!(current_owner().as_ref(), Some(&second.owner));
            attachment_id()
        })
        .await;
        assert_eq!(current_owner().as_ref(), Some(&first.owner));
        (first_id, second_id)
    })
    .await;
    assert!(current_owner().is_none());
    for id in [&absent, &ids.0, &ids.1] {
        assert_eq!(id.len(), 36);
        assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }
    assert_ne!(absent, ids.0);
    assert_ne!(ids.0, ids.1);
}
