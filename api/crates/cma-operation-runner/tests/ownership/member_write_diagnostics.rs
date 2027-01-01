use cma_operation_runner::agent_ownership::{
    member_timing::{hash, AdmissionTiming},
    member_write_diagnostics::{
        member_command_deadline, member_command_outcome, unfinished_member_command, CommandTiming,
        MemberWrite, MemberWriteContext,
    },
};
use mongodb::{
    bson::Document,
    bson::{doc, spec::BinarySubtype, Binary},
    error::ErrorKind,
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

struct TestContext;
impl MemberWriteContext for TestContext {
    fn session_mismatch(_: &Document, _: &str) -> bool {
        false
    }
    fn first_permit(_: &Document) -> Option<u64> {
        None
    }
    fn member_permit(_: &Document, _: &str) -> Option<u64> {
        None
    }
    fn labels() -> (&'static str, &'static str) {
        ("unattributed", "unspecified")
    }
}

struct Output(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn member_write_diagnostics_distinguish_queue_expiry_and_write_conflict() {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let output = Arc::clone(&bytes);
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(move || Output(Arc::clone(&output)))
        .finish();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .unwrap();
    tracing::subscriber::with_default(subscriber, || {
        runtime.block_on(async {
            let now = Instant::now();
            let queue = AdmissionTiming::start(
                "fixture-member",
                "renew",
                now,
                now + Duration::from_millis(4),
            );
            tokio::time::advance(Duration::from_millis(4)).await;
            drop(queue);

            let mut permit = AdmissionTiming::start(
                "fixture-member",
                "renew",
                Instant::now(),
                Instant::now() + Duration::from_secs(1),
            )
            .unwrap();
            permit.acquired(Instant::now());
            tokio::time::advance(Duration::from_millis(3)).await;
            drop(permit);

            let mut deadline = CommandTiming::<TestContext>::start("deadline-fixture", None).unwrap();
            deadline.deadline();
            drop(deadline);

            let session = doc! { "id": Binary {
                subtype: BinarySubtype::Uuid, bytes: vec![31; 16]
            }};
            let trace = MemberWrite::<TestContext>::start(
                "acquire",
                "fixture-member",
                Some("fixture-prior-member"),
                None,
                Some(&session),
            );
            let error: mongodb::error::CommandError =
                mongodb::bson::deserialize_from_document(doc! {
                    "code": 112, "codeName": "WriteConflict", "errmsg": "fixture-error-details"
                })
                .unwrap();
            let result = trace
                .observe(std::future::ready(Err(ErrorKind::Command(error).into())))
                .await;
            assert!(result.is_err());

            for (operation, session) in [
                ("session-without-id", doc! {}),
                ("session-with-nonbinary-id", doc! { "id": "fixture-text-id" }),
            ] {
                let mut trace =
                    CommandTiming::<TestContext>::start(operation, Some(&session)).unwrap();
                trace.deadline();
            }
        });
    });
    let log = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
    assert!(log.contains("outcome=\"queue_deadline\" queue_wait_us=4000"));
    assert!(log.contains("permit_hold_us=3000"));
    let matching_session = format!("session_sha256=\"{}\"", hash([31u8; 16]));
    let acquire: Vec<_> = log
        .lines()
        .filter(|line| line.contains("operation=\"acquire\""))
        .collect();
    assert_eq!(acquire.len(), 2);
    assert!(acquire.iter().all(|line| line.contains(&matching_session)));
    for operation in ["session-without-id", "session-with-nonbinary-id"] {
        let rows: Vec<_> = log.lines().filter(|line| line.contains(operation)).collect();
        assert_eq!(rows.len(), 1, "{operation}");
        assert!(!rows[0].contains("session_sha256=\""), "{operation}");
    }
    assert!(log.contains(&format!(
        "prior_member_sha256=\"{}\"",
        hash("fixture-prior-member")
    )));
    assert!(log.contains("outcome=\"write_conflict\" driver_code=112"));
    let deadline: Vec<_> = log
        .lines()
        .filter(|line| line.contains("deadline-fixture"))
        .collect();
    assert_eq!(deadline.len(), 1);
    assert!(deadline[0].contains("outcome=\"deadline\""));
    assert!(!log.contains("fixture-member"));
    assert!(!log.contains("fixture-prior-member"));
    assert!(!log.contains("fixture-error-details"));
}

#[test]
fn member_command_outcomes_keep_driver_code_and_drop_state_distinct() {
    for initial in [false, true] {
        let mut finished = initial;
        assert_eq!(member_command_deadline(&mut finished), "deadline");
        assert!(finished);
        assert!(!unfinished_member_command(finished));
    }
    assert_eq!(member_command_outcome(None), "ok");
    assert_eq!(member_command_outcome(Some(Some(112))), "write_conflict");
    assert_eq!(member_command_outcome(Some(None)), "driver_error");
    assert_eq!(member_command_outcome(Some(Some(11000))), "driver_error");
    assert!(unfinished_member_command(false));
    assert!(!unfinished_member_command(true));
}
