use super::{ClaimLog, End, Operation};
use crate::sandbox::worker::fenced_timeout::{ExecError, Outcome};
use crate::store::LifecycleRecord;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use mongodb::bson::{doc, DateTime};
use serde_json::Value;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing_subscriber::fmt::MakeWriter;

const ID: &str = "0123456789abcdef0123456789abcdef";
const FOREIGN: &str = "untrusted fixture text";

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl MakeWriter<'_> for Output {
    type Writer = Self;

    fn make_writer(&self) -> Self::Writer {
        self.clone()
    }
}

fn capture(work: impl FnOnce()) -> Vec<Value> {
    let output = Output::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .without_time()
        .with_current_span(false)
        .with_span_list(false)
        .with_writer(output.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let span = tracing::info_span!("fixture", context = FOREIGN);
        let _entered = span.enter();
        work();
    });
    let bytes = output.0.lock().unwrap();
    let logs = std::str::from_utf8(&bytes).unwrap();
    assert!(!logs.contains(FOREIGN), "{logs}");
    logs.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn agent(id: &str, attempts: i32) -> LifecycleRecord {
    mongodb::bson::deserialize_from_document(doc! {
        "_id": id,
        "owner": FOREIGN,
        "key": FOREIGN,
        "input": { "request": { "name": FOREIGN, "initial_message": FOREIGN } },
        "status": "running",
        "phase": FOREIGN,
        "events": [{
            "sequence": 1_i64, "phase": FOREIGN, "status": FOREIGN,
            "message": FOREIGN, "occurred_at": "1970-01-01T00:00:00Z",
        }],
        "error": FOREIGN,
        "attempts": attempts,
        "created_at": DateTime::from_millis(0),
        "updated_at": DateTime::from_millis(0),
        "document_schema_version": 1_i64,
    })
    .unwrap()
}

#[test]
fn emits_on_fifth_attempt_and_strictly_after_fifteen_minutes() {
    let logs = capture(|| {
        let slots = Mutex::new(ClaimLog::default());
        let now = Instant::now();
        Operation::agent(&agent(ID, 4), Some(9)).claimed_at(&slots, || now, 900_000);
        Operation::agent(&agent(ID, 5), Some(9)).claimed_at(&slots, || now, 1);
        Operation::agent(&agent("fedcba9876543210fedcba9876543210", 1), Some(10)).claimed_at(
            &slots,
            || now,
            900_001,
        );
    });
    assert_eq!(logs.len(), 2);
    assert_eq!(
        logs[0]["fields"],
        serde_json::json!({
            "message": "Lifecycle operation claimed",
            "operation_id": ID, "kind": "create_agent", "status": "running",
            "phase": "unrecorded", "step": "unrecorded", "attempts": 5,
            "fence": 9, "age_seconds": 0, "last_error_kind": "unclassified",
        })
    );
    assert_eq!(logs[1]["fields"]["age_seconds"], 900);
    assert_eq!(logs[1]["fields"]["attempts"], 1);
    assert!(logs[0].get("span").is_none());
}

#[test]
fn claims_are_rate_limited_per_operation_and_terminal_lines_are_independent() {
    let logs = capture(|| {
        let slots = Mutex::new(ClaimLog::default());
        let start = Instant::now();
        let operation = Operation::agent(&agent(ID, 5), Some(9));
        operation.claimed_at(&slots, || start, 1);
        operation.claimed_at(&slots, || start + Duration::from_millis(59_999), 60_000);
        operation.finished_at(End::Succeeded, 60_000);
        Operation::agent(&agent(FOREIGN, 5), Some(10)).claimed_at(&slots, || start, 1);
        operation.claimed_at(&slots, || start + Duration::from_secs(60), 60_001);
    });
    assert_eq!(logs.len(), 4);
    assert_eq!(
        logs[1]["fields"],
        serde_json::json!({
            "message": "Lifecycle operation ended", "operation_id": ID, "kind": "create_agent",
            "outcome": "Succeeded", "attempts": 5, "age_seconds": 60,
        })
    );
    assert!(logs[2]["fields"]["operation_id"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert_eq!(logs[3]["fields"]["operation_id"], ID);
    assert_eq!(logs[3]["fields"]["message"], "Lifecycle operation claimed");
}

#[test]
fn sandbox_dispatch_logs_only_terminal_results() {
    let logs = capture(|| {
        let lease = ActiveOpLease::successor(
            None,
            FOREIGN.into(),
            MajorOpKind::ProvisionSandbox,
            FOREIGN.into(),
            0,
        )
        .unwrap();
        let operation = Operation::numbered(&lease, "provisioning", 4);
        operation.claimed_at(&Mutex::new(ClaimLog::default()), Instant::now, 1);
        for outcome in [
            Outcome::RetryScheduled,
            Outcome::AwaitingQuiescence,
            Outcome::StaleFence,
            Outcome::Superseded,
        ] {
            operation.dispatch_finished(&Ok(outcome));
        }
        operation.dispatch_finished(&Err(ExecError::InvalidDeadline));
        operation.dispatch_finished(&Ok(Outcome::Published));
        operation.dispatch_finished(&Ok(Outcome::RolledBack));
        Operation::agent(&agent(ID, 4), Some(9)).finished_at(End::Failed, 900_000);
    });
    assert_eq!(logs.len(), 3);
    let fields = &logs[0]["fields"];
    assert_eq!(fields["attempts"], 5);
    assert_eq!(fields["status"], "provisioning");
    assert_eq!(fields["phase"], "executing");
    assert_eq!(fields["age_seconds"], 0);
    assert_eq!(fields["last_error_kind"], "unrecorded");
    assert_eq!(logs[1]["fields"]["operation_id"], fields["operation_id"]);
    assert_eq!(logs[1]["fields"]["outcome"], "Succeeded");
    assert_eq!(logs[2]["fields"]["outcome"], "RolledBack");
}

#[test]
fn serving_format_excludes_ambient_span_and_request_fields() {
    let output = Output::default();
    let subscriber = crate::runtime_request_audit::serving_subscriber(
        tracing_subscriber::EnvFilter::new("info"),
        output.clone(),
    );
    tracing::subscriber::with_default(subscriber, || {
        let span = tracing::info_span!("fixture", context = FOREIGN);
        let _entered = span.enter();
        let slots = Mutex::new(ClaimLog::default());
        let operation = Operation::agent(&agent(ID, 5), Some(9));
        operation.claimed_at(&slots, Instant::now, 1);
        operation.finished_at(End::Succeeded, 1);
    });
    let bytes = output.0.lock().unwrap();
    let logs = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(logs.lines().count(), 2, "{logs}");
    assert!(logs.contains(ID), "{logs}");
    assert!(logs.contains("Lifecycle operation claimed"), "{logs}");
    assert!(logs.contains("Lifecycle operation ended"), "{logs}");
    assert!(!logs.contains(FOREIGN), "{logs}");
    assert!(!logs.contains("fixture"), "{logs}");
}
