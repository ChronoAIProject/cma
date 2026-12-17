use serde::Serialize;
use std::time::Instant;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Phase {
    Ordinary,
    Mcp,
    RequestBinding,
    Rest,
    PermissionsRevoked,
    PermissionsRestored,
    ServiceRevoked,
    ServiceRestored,
    OrdinaryRevoked,
    ProofRevoked,
    ProofRestored,
    Stop,
    ShutdownAcknowledged,
    ListenerClosed,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Started,
    Passed,
    Failed,
}

#[derive(Serialize)]
struct Event<'a> {
    phase: Phase,
    status: Status,
    elapsed_ms: u128,
    http_statuses: &'a [u16],
}

pub(super) struct Receipt {
    phase: Phase,
    start: Instant,
    statuses: Vec<u16>,
    finished: bool,
}

impl Receipt {
    pub(super) fn start(phase: Phase) -> Self {
        let receipt = Self {
            phase,
            start: Instant::now(),
            statuses: Vec::new(),
            finished: false,
        };
        receipt.emit(Status::Started);
        receipt
    }

    pub(super) fn status(&mut self, status: u16) {
        self.statuses.push(status);
    }

    pub(super) fn pass(mut self) {
        self.emit(Status::Passed);
        self.finished = true;
    }

    fn emit(&self, status: Status) {
        // Only closed enums, timings and status codes enter this output channel.
        // The supervisor discards all other test output, including panic payloads.
        eprintln!(
            "CMA_NYXID_PAIR_V1 {}",
            serde_json::to_string(&Event {
                phase: self.phase,
                status,
                elapsed_ms: self.start.elapsed().as_millis(),
                http_statuses: &self.statuses,
            })
            .unwrap()
        );
    }
}

impl Drop for Receipt {
    fn drop(&mut self) {
        if !self.finished {
            self.emit(Status::Failed);
        }
    }
}

#[test]
fn stop_reports_its_own_http_statuses_outcome_and_elapsed_time() {
    use serde_json::{json, Value};
    use std::{process::Command, time::Duration};

    const EMIT_FIXTURE: &str = "CMA_TEST_PAIR_STOP_RECEIPTS";
    const STOP_ELAPSED_MS: u64 = 20;
    if std::env::var_os(EMIT_FIXTURE).is_some() {
        let mut previous = Receipt::start(Phase::ProofRestored);
        previous.status(200);
        previous.pass();

        let mut passed = Receipt::start(Phase::Stop);
        passed.start -= Duration::from_millis(STOP_ELAPSED_MS);
        passed.status(401);
        passed.status(403);
        passed.pass();

        let mut failed = Receipt::start(Phase::Stop);
        failed.start -= Duration::from_millis(STOP_ELAPSED_MS);
        failed.status(401);
        failed.status(500);
        drop(failed);
        return;
    }

    let module = module_path!().split_once("::").unwrap().1;
    let test = format!("{module}::stop_reports_its_own_http_statuses_outcome_and_elapsed_time");
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test, "--nocapture"])
        .env(EMIT_FIXTURE, "1")
        .output()
        .unwrap();
    assert!(output.status.success());

    let events: Vec<Value> = std::str::from_utf8(&output.stderr)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("CMA_NYXID_PAIR_V1 "))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.len(), 6);
    assert_eq!(events[1]["phase"], "proof_restored");
    assert_eq!(events[1]["http_statuses"], json!([200]));
    for (started, finished, expected_status, expected_codes) in [
        (&events[2], &events[3], "passed", [401, 403]),
        (&events[4], &events[5], "failed", [401, 500]),
    ] {
        assert_eq!(started["phase"], "stop");
        assert_eq!(started["status"], "started");
        assert_eq!(started["http_statuses"], json!([]));
        let elapsed_ms = finished["elapsed_ms"].as_u64().unwrap();
        assert!(elapsed_ms >= STOP_ELAPSED_MS);
        assert_eq!(
            *finished,
            json!({
                "phase": "stop",
                "status": expected_status,
                "elapsed_ms": elapsed_ms,
                "http_statuses": expected_codes,
            })
        );
    }
}
