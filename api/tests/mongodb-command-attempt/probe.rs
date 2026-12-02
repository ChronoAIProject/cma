use mongodb::{
    Client,
    bson::{Document, doc},
    event::{EventHandler, cmap::CmapEvent, command::CommandEvent},
    options::ClientOptions,
    otel::OpentelemetryOptions,
};
use opentelemetry::{
    Context, InstrumentationScope, KeyValue,
    trace::{Span, SpanBuilder, SpanContext, Status, Tracer, TracerProvider, noop::NoopSpan},
};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

#[derive(Default)]
struct Observed {
    commands: BTreeMap<String, usize>,
    spans: BTreeMap<String, usize>,
    attributes: BTreeMap<String, usize>,
    providers: usize,
    span_errors: usize,
    checked_out: usize,
    checked_in: usize,
    checkout_failed: usize,
}

#[derive(Clone)]
struct Provider(Arc<Mutex<Observed>>);
struct CountingTracer(Arc<Mutex<Observed>>);
struct CountingSpan {
    inner: NoopSpan,
    observed: Arc<Mutex<Observed>>,
}

impl TracerProvider for Provider {
    type Tracer = CountingTracer;
    fn tracer_with_scope(&self, _: InstrumentationScope) -> Self::Tracer {
        self.0.lock().unwrap().providers += 1;
        CountingTracer(self.0.clone())
    }
}

impl Tracer for CountingTracer {
    type Span = CountingSpan;
    fn build_with_context(&self, builder: SpanBuilder, _: &Context) -> Self::Span {
        let mut observed = self.0.lock().unwrap();
        // Retain only the operation/command name, never namespace or values.
        let name = builder.name.split_whitespace().next().unwrap().to_string();
        *observed.spans.entry(name).or_default() += 1;
        for attr in builder.attributes.unwrap_or_default() {
            *observed.attributes.entry(attr.key.to_string()).or_default() += 1;
        }
        CountingSpan {
            inner: NoopSpan::DEFAULT,
            observed: self.0.clone(),
        }
    }
}

impl Span for CountingSpan {
    fn add_event_with_timestamp<T: Into<Cow<'static, str>>>(
        &mut self,
        _: T,
        _: SystemTime,
        _: Vec<KeyValue>,
    ) {
    }
    fn span_context(&self) -> &SpanContext {
        self.inner.span_context()
    }
    fn is_recording(&self) -> bool {
        true
    }
    fn set_attribute(&mut self, attr: KeyValue) {
        *self
            .observed
            .lock()
            .unwrap()
            .attributes
            .entry(attr.key.to_string())
            .or_default() += 1;
    }
    fn set_status(&mut self, status: Status) {
        if matches!(status, Status::Error { .. }) {
            self.observed.lock().unwrap().span_errors += 1;
        }
    }
    fn update_name<T: Into<Cow<'static, str>>>(&mut self, _: T) {}
    fn add_link(&mut self, _: SpanContext, _: Vec<KeyValue>) {}
    fn end_with_timestamp(&mut self, _: SystemTime) {}
}

fn snapshot(observed: &Arc<Mutex<Observed>>) -> Value {
    let o = observed.lock().unwrap();
    json!({
        "driver_sites": mongodb::otel::command_attempt_test_sites::snapshot(),
        "otel_sites": opentelemetry::command_attempt_test_sites::snapshot(),
        "providers": o.providers, "spans": o.spans, "attributes": o.attributes,
        "span_errors": o.span_errors, "commands": o.commands,
        "checked_out": o.checked_out, "checked_in": o.checked_in,
        "checkout_failed": o.checkout_failed,
    })
}

async fn settled(observed: &Arc<Mutex<Observed>>) {
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            {
                let o = observed.lock().unwrap();
                if o.checked_out == o.checked_in {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("all checked-out connections must return after cancellation");
}

fn command_count(observed: &Arc<Mutex<Observed>>, kind: &str, command: &str) -> usize {
    *observed
        .lock()
        .unwrap()
        .commands
        .get(&format!("{kind}:{command}"))
        .unwrap_or(&0)
}

async fn matrix(mode: &str) -> Value {
    let enabled = matches!(mode, "on" | "fallback-on");
    assert!(enabled || matches!(mode, "off" | "fallback-off"));
    let observed = Arc::new(Mutex::new(Observed::default()));
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("owned fixture URI required");
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some("command-attempt-probe".into());
    options.server_selection_timeout = Some(Duration::from_secs(10));
    options.connect_timeout = Some(Duration::from_secs(5));
    options.max_pool_size = Some(2);
    options.retry_reads = Some(true);
    options.tracing = Some(
        OpentelemetryOptions::builder()
            .enabled(enabled)
            .query_text_max_length(256usize)
            .tracer_provider(Provider(observed.clone()))
            .build(),
    );
    if mode.starts_with("fallback-") {
        options.tracing.as_mut().unwrap().enabled = None;
    }
    #[cfg(feature = "candidate")]
    let attempts = {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let attempts = Arc::new(AtomicUsize::new(0));
        let observed_attempts = attempts.clone();
        options.command_attempt_observer = Some(Arc::new(move || {
            observed_attempts.fetch_add(1, Ordering::Relaxed);
        }));
        move || attempts.load(Ordering::Relaxed)
    };
    let events = observed.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let (kind, name) = match event {
            CommandEvent::Started(e) => ("started", e.command_name),
            CommandEvent::Succeeded(e) => ("succeeded", e.command_name),
            CommandEvent::Failed(e) => ("failed", e.command_name),
            _ => return,
        };
        *events
            .lock()
            .unwrap()
            .commands
            .entry(format!("{kind}:{name}"))
            .or_default() += 1;
    }));
    let pool = observed.clone();
    options.cmap_event_handler = Some(EventHandler::callback(move |event| {
        let mut o = pool.lock().unwrap();
        match event {
            CmapEvent::ConnectionCheckedOut(_) => o.checked_out += 1,
            CmapEvent::ConnectionCheckedIn(_) => o.checked_in += 1,
            CmapEvent::ConnectionCheckoutFailed(_) => o.checkout_failed += 1,
            _ => {}
        }
    }));
    let client = Client::with_options(options).unwrap();
    let database = client.database(&format!("command_attempt_probe_{}", std::process::id()));
    let collection = database.collection::<Document>("items");
    let admin = client.database("admin");
    let mut phases = BTreeMap::new();
    phases.insert("construct", snapshot(&observed));
    #[cfg(feature = "candidate")]
    {
        let expected_before_first_use = usize::from(mode == "on");
        assert_eq!(
            observed.lock().unwrap().providers,
            expected_before_first_use
        );
        let barrier = Arc::new(tokio::sync::Barrier::new(4));
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..4 {
            let barrier = barrier.clone();
            let cold_clone = client.clone();
            tasks.spawn(async move {
                barrier.wait().await;
                cold_clone
                    .database("admin")
                    .run_command(doc! {"ping": 1})
                    .await
                    .unwrap();
            });
        }
        while let Some(ping) = tasks.join_next().await {
            ping.unwrap();
        }
        assert_eq!(observed.lock().unwrap().providers, usize::from(enabled));
        assert_eq!(attempts(), 4);
        // A rejected synthetic authentication command reaches MongoDB and is redacted.
        let before = attempts();
        let _ = admin
            .run_command(doc! {"saslStart": 1, "mechanism": "fixture"})
            .await
            .unwrap_err();
        assert_eq!(command_count(&observed, "started", "saslStart"), 1);
        assert_eq!(attempts(), before);
    }
    collection
        .insert_many((0..8).map(|id| doc! {"_id": id}))
        .await
        .unwrap();
    let mut cursor = collection
        .find(doc! {})
        .sort(doc! {"_id": 1})
        .batch_size(2)
        .await
        .unwrap();
    let mut ids = Vec::new();
    while cursor.advance().await.unwrap() {
        ids.push(
            cursor
                .deserialize_current()
                .unwrap()
                .get_i32("_id")
                .unwrap(),
        );
    }
    assert_eq!(ids, (0..8).collect::<Vec<_>>());
    assert!(command_count(&observed, "succeeded", "getMore") >= 3);
    drop(cursor);
    phases.insert("paged_read", snapshot(&observed));

    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    let read = collection
        .find_one(doc! {"_id": 0})
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.get_i32("_id").unwrap(), 0);
    collection
        .insert_one(doc! {"_id": 8})
        .session(&mut session)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    assert!(
        collection
            .find_one(doc! {"_id": 8})
            .await
            .unwrap()
            .is_some()
    );
    phases.insert("transaction_commit", snapshot(&observed));
    session.start_transaction().await.unwrap();
    collection
        .insert_one(doc! {"_id": 9})
        .session(&mut session)
        .await
        .unwrap();
    session.abort_transaction().await.unwrap();
    assert!(
        collection
            .find_one(doc! {"_id": 9})
            .await
            .unwrap()
            .is_none()
    );
    drop(session);
    phases.insert("transaction_abort", snapshot(&observed));

    let error = database
        .run_command(doc! {"fixtureInvalidCommand": 1})
        .await
        .unwrap_err();
    let error_code = match *error.kind {
        mongodb::error::ErrorKind::Command(ref err) => err.code,
        ref other => panic!("expected command error, got {other:?}"),
    };
    assert_eq!(error_code, 59);
    phases.insert("server_error", snapshot(&observed));

    admin
        .run_command(
            doc! {"configureFailPoint": "failCommand", "mode": {"times": 1},
            "data": {"failCommands": ["find"], "errorCode": 91}},
        )
        .await
        .unwrap();
    let started_before = command_count(&observed, "started", "find");
    #[cfg(feature = "candidate")]
    let attempts_before_retry = attempts();
    let failed_before = command_count(&observed, "failed", "find");
    assert!(
        collection
            .find_one(doc! {"_id": 1})
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        command_count(&observed, "started", "find") - started_before,
        2
    );
    assert_eq!(
        command_count(&observed, "failed", "find") - failed_before,
        1
    );
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    #[cfg(feature = "candidate")]
    // Two find attempts plus the failpoint reset command.
    assert_eq!(attempts() - attempts_before_retry, 3);
    phases.insert("retried_read", snapshot(&observed));

    let configured = admin
        .run_command(
            doc! {"configureFailPoint": "failCommand", "mode": {"times": 1},
            "data": {"failCommands": ["find"], "blockConnection": true, "blockTimeMS": 5000}},
        )
        .await
        .unwrap();
    let prior = match configured.get("count").unwrap() {
        mongodb::bson::Bson::Int32(count) => i64::from(*count),
        mongodb::bson::Bson::Int64(count) => *count,
        _ => panic!("failpoint count must be an integer"),
    };
    #[cfg(feature = "candidate")]
    let attempts_before_cancel = attempts();
    let pending_collection = collection.clone();
    let pending = tokio::spawn(async move { pending_collection.find_one(doc! {"_id": 2}).await });
    admin
        .run_command(
            doc! {"waitForFailPoint": "failCommand", "timesEntered": prior + 1, "maxTimeMS": 8000},
        )
        .await
        .unwrap();
    assert!(
        !pending.is_finished(),
        "find must still be blocked before abort"
    );
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    #[cfg(feature = "candidate")]
    // The blocked find and the waitForFailPoint command both entered the executor.
    assert_eq!(attempts() - attempts_before_cancel, 2);
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let ping = admin.run_command(doc! {"ping": 1}).await.unwrap();
    assert_eq!(ping.get_f64("ok").unwrap(), 1.0);
    settled(&observed).await;
    assert!(
        collection
            .find_one(doc! {"_id": 3})
            .await
            .unwrap()
            .is_some()
    );
    phases.insert("cancel_and_reuse", snapshot(&observed));

    let mut cursor = collection
        .find(doc! {})
        .sort(doc! {"_id": 1})
        .await
        .unwrap();
    let mut final_ids = Vec::new();
    while cursor.advance().await.unwrap() {
        final_ids.push(
            cursor
                .deserialize_current()
                .unwrap()
                .get_i32("_id")
                .unwrap(),
        );
    }
    assert_eq!(final_ids, (0..9).collect::<Vec<_>>());
    drop(cursor);
    database.drop().await.unwrap();
    drop(collection);
    drop(database);
    drop(admin);
    client.shutdown().await;
    settled(&observed).await;
    let final_counts = snapshot(&observed);
    assert_eq!(final_counts["checkout_failed"], 0);
    assert!(command_count(&observed, "succeeded", "commitTransaction") >= 1);
    assert!(command_count(&observed, "succeeded", "abortTransaction") >= 1);
    json!({"mode": mode, "matrix_complete": true, "phases": phases,
        "outcome": {"paged_ids": ids, "final_ids": final_ids, "error_code": error_code,
            "retried_read_attempts": 2, "cancelled_after_failpoint_entry": true,
            "pool_reused": true, "transaction_committed": true, "transaction_aborted": true},
        "final": final_counts})
}

#[tokio::main]
async fn main() {
    let mode = std::env::args().nth(1).expect("off/on mode required");
    let report_path = std::env::args().nth(2).expect("report path required");
    let result = tokio::time::timeout(Duration::from_secs(90), matrix(&mode))
        .await
        .expect("matrix timeout");
    std::fs::write(report_path, serde_json::to_vec_pretty(&result).unwrap()).unwrap();
    println!("matrix_complete mode={mode}");
    let final_counts = &result["final"];
    if mode.ends_with("off") {
        assert_eq!(
            final_counts["driver_sites"],
            json!([0, 0, 0, 0, 0, 0, 0, 0, 0]),
            "OFF tracing driver sites must all be zero"
        );
        assert_eq!(
            final_counts["otel_sites"],
            json!([0, 0]),
            "OFF context constructor/attachment must be zero"
        );
        assert_eq!(final_counts["providers"], 0);
        assert_eq!(final_counts["spans"], json!({}));
    } else {
        for value in final_counts["driver_sites"]
            .as_array()
            .unwrap()
            .iter()
            .chain(final_counts["otel_sites"].as_array().unwrap())
        {
            assert!(value.as_u64().unwrap() > 0, "ON counter must execute");
        }
        assert_eq!(final_counts["providers"], 1);
        assert_eq!(final_counts["spans"]["transaction"], 2);
        assert!(final_counts["span_errors"].as_u64().unwrap() >= 2);
    }
    println!("tracing_assertions_pass mode={mode}");
}
