//! What a refusal tells about a supplied secret: nothing, neither in its error nor in a log.

use super::binding_credentials::{bound, changed, credential, row, Fixture, OTHER, ROWS, SECRET};
use super::played_server::{self, refused};
use cma_core_store::binding_credentials::BindingCredentialError;
use std::sync::{Arc, Mutex};
use tracing::{
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    Event, Metadata, Subscriber,
};

/// Everything that is logged on this thread.
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<String>>);

impl Visit for &Logs {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let text = format!("{field}={value:?}\n");
        self.0.lock().unwrap().push_str(&text);
    }
}

impl Subscriber for Logs {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &Attributes<'_>) -> Id {
        span.record(&mut &*self);
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, values: &Record<'_>) {
        values.record(&mut &*self);
    }
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        event.record(&mut &*self);
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// Whether a text holds any four characters of the secret in a row.
fn tells(text: &str) -> bool {
    let mut parts = SECRET.as_bytes().windows(4);
    parts.any(|part| text.contains(std::str::from_utf8(part).unwrap()))
}

fn refusal<T>(result: Result<T, BindingCredentialError>) -> String {
    match result {
        Err(error) => format!("{error:?}"),
        Ok(_) => panic!("the credential was accepted"),
    }
}

#[tokio::test]
async fn a_refusal_tells_no_part_of_a_secret() {
    let logs = Logs::default();
    let _capture = tracing::subscriber::set_default(logs.clone());
    // A second subscriber keeps every event enabled, whichever test reaches it first.
    let _second = tracing::Dispatch::new(Logs::default());
    tracing::trace!(probe = "captured");
    let fixture = Fixture::new().await;
    let mut session = fixture.client.start_session().await.unwrap();
    let rows = fixture.rows(played_server::DATABASE);
    let known = credential(SECRET);
    let mut told = Vec::new();

    let damaged = || {
        [
            changed("owner", "other"),
            changed("grant_fingerprint", "0".repeat(64)),
            changed("generation", 4_i64),
            changed("value", "another-name|sealed"),
            changed("value", 7_i32),
            row(OTHER),
        ]
    };
    for stored in damaged() {
        fixture.find(vec![stored]);
        told.push(refusal(rows.current(&mut session, &bound()).await));
    }
    for stored in damaged() {
        fixture.find(vec![stored]);
        told.push(refusal(rows.retain(&mut session, &known).await));
    }
    fixture.find(vec![row(SECRET), changed("owner", "other")]);
    let removed = rows
        .forget(&mut session, &known.sandbox, &known.owner)
        .await;
    told.push(refusal(removed));

    // The driver refuses each command.
    fixture.server.lock().unwrap().find(ROWS, refused());
    told.push(refusal(rows.current(&mut session, &bound()).await));
    fixture.server.lock().unwrap().inserts.push_back(refused());
    told.push(refusal(rows.retain(&mut session, &known).await));
    fixture.find(vec![row(SECRET)]);
    fixture.server.lock().unwrap().deletes.push_back(refused());
    let removed = rows
        .forget(&mut session, &known.sandbox, &known.owner)
        .await;
    told.push(refusal(removed));

    assert!(fixture.opened() > 0, "secrets were opened");
    assert!(tells(SECRET) && tells(&SECRET[5..9]) && !tells(OTHER));
    for text in &told {
        assert!(!tells(text), "a refusal tells a part of the secret");
    }
    let logged = logs.0.lock().unwrap();
    assert!(logged.contains("captured"));
    assert!(!tells(&logged), "a log tells a part of the secret");
}
