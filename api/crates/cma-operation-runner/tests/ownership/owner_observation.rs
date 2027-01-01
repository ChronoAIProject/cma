use cma_operation_runner::agent_ownership::owner_observation::{remaining_lease_ms, renewal_text};
use cma_operation_runner::agent_ownership::renewal_diagnostics::RenewalDiagnostic;
use cma_operation_runner::agent_ownership::OwnershipToken;
use cma_types::AgentId;
use mongodb::{
    bson::{deserialize_from_document, doc},
    error::{CommandError, Error, ErrorKind},
};
use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

#[test]
fn only_a_present_lease_time_that_is_not_negative_is_reported() {
    for (observed, reported) in [
        (None, None),
        (Some(i64::MIN), None),
        (Some(-1), None),
        (Some(0), Some(0)),
        (Some(1), Some(1)),
        (Some(i64::MAX), Some(i64::MAX as u64)),
    ] {
        assert_eq!(remaining_lease_ms(observed), reported, "{observed:?}");
    }
}

struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn token(agent: &str) -> OwnershipToken {
    OwnershipToken {
        agent_id: AgentId(agent.into()),
        instance_id: "observed-member".into(),
        epoch: 7,
        protocol: 1,
    }
}

fn command_error(code: i32) -> Error {
    let error = deserialize_from_document::<CommandError>(doc! {
        "code": code,
        "codeName": "Synthetic",
        "errmsg": "synthetic driver message",
    })
    .unwrap();
    ErrorKind::Command(error).into()
}

#[test]
fn renewal_records_name_the_driver_failure_without_its_message() {
    assert!(renewal_text(None).names_one_owner);
    assert!(!renewal_text(Some(1)).names_one_owner);

    let output = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer({
            let output = output.clone();
            move || Log(output.clone())
        })
        .finish();
    let owners = [token("observed-agent"), token("observed-peer")];
    tracing::subscriber::with_default(subscriber, || {
        let mut single = RenewalDiagnostic::new(&owners[0]);
        assert_eq!(single.token(), &owners[0]);
        // Attempts count only after admission has been observed.
        single.start_attempt();
        let now = Instant::now();
        single.observe_admission(now, now + Duration::from_secs(5));
        single.start_attempt();
        single.start_attempt();
        single.backoff_completed(Duration::from_millis(30));
        single.backoff_completed(Duration::from_millis(12));
        single.phase("fence_member");
        single.driver_error(&command_error(112));
        single.finish(Some("transaction_failed"));

        for error in [
            io::Error::from_raw_os_error(54).into(),
            Error::custom("synthetic driver message"),
        ] {
            let mut batch = RenewalDiagnostic::for_batch(&owners);
            batch.phase("commit");
            batch.driver_error(&error);
            batch.finish(Some("commit_failed"));
        }
    });

    let output = String::from_utf8(output.lock().unwrap().clone()).unwrap();
    for private in [
        "synthetic driver message",
        "observed-agent",
        "observed-peer",
        "observed-member",
    ] {
        assert!(!output.contains(private), "{private}");
    }
    let records: Vec<serde_json::Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let field = |row: usize, name: &str| records[row]["fields"][name].clone();
    assert_eq!(records.len(), 4);
    assert_eq!(field(0, "message"), "Agent ownership renewal timing");
    assert_eq!(field(0, "operation"), "renew");
    assert_eq!(field(0, "transaction_attempts"), 2);
    assert_eq!(field(0, "completed_backoff_ms"), 42);
    assert_eq!(field(1, "message"), "Agent ownership renewal failed");
    assert_eq!(field(1, "epoch"), 7);
    assert_eq!(field(1, "last_driver_phase"), "fence_member");
    assert_eq!(field(1, "last_driver_kind"), "command");
    assert_eq!(field(1, "last_driver_code"), 112);
    for row in [2, 3] {
        assert_eq!(
            field(row, "message"),
            "Agent ownership batch renewal failed"
        );
        assert_eq!(field(row, "batch_size"), 2);
        assert!(field(row, "epoch").is_null());
        assert!(field(row, "last_driver_code").is_null());
    }
    assert_eq!(field(2, "last_driver_kind"), "io");
    assert_eq!(field(2, "last_driver_os_code"), 54);
    assert_eq!(field(3, "last_driver_kind"), "other");
}
