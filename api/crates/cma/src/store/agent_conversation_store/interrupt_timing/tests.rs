use super::Stage;
use cma_core_store::conversation_interrupt_timing::classify_write_admission;
use layer2_core::sandbox::{
    agent_io::{CommandClaim, InterruptBindReject},
    store::SandboxStoreError,
    AgentLogKind, AgentOperationDelivery, AgentOperationKind,
};
use std::time::Duration;

const SLOW: Duration = Duration::from_millis(100);
use std::sync::{Arc, Mutex};
use tokio::time::advance;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn capture() -> (Logs, tracing::subscriber::DefaultGuard) {
    let logs = Logs::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    (logs, tracing::subscriber::set_default(subscriber))
}

fn fixture() -> (CommandClaim, AgentLogKind) {
    let claim = CommandClaim {
        agent_id: layer2_core::AgentId("private-agent".into()),
        command_id: layer2_core::ids::AgentCommandId(format!("{}private-tail", "a".repeat(128))),
        holder: "private-holder".into(),
        fence: 1,
    };
    let event = AgentLogKind::OperationDeliveryChanged {
        operation_sequence: 8,
        operation: AgentOperationKind::Interrupt,
        state: AgentOperationDelivery::DispatchFenced,
    };
    (claim, event)
}

#[tokio::test(start_paused = true)]
async fn one_slow_claim_aggregates_attempts_and_distinguishes_each_stage() {
    let (logs, _guard) = capture();
    let (claim, event) = fixture();
    let (operation, mut timer) = classify_write_admission(Some(&claim), Some(&event));
    assert_eq!(operation, "agent_interrupt");
    for (stage, ms) in [
        (Stage::AgentWrites, 1),
        (Stage::PlatformGuard, 2),
        (Stage::Adoption, 3),
        (Stage::Backoff, 4),
        (Stage::MemberAdmission, 5),
        (Stage::Transaction, 6),
        (Stage::Backoff, 7),
        (Stage::MemberAdmission, 8),
        (Stage::Transaction, 9),
        (Stage::Reconciliation, 10),
    ] {
        advance(Duration::from_millis(ms)).await;
        timer.enter(stage);
    }
    for code in [112, 50] {
        let error = mongodb::bson::deserialize_from_document(mongodb::bson::doc! {
            "code": code, "codeName": "fixture", "errmsg": "private-error"
        })
        .unwrap();
        timer.driver_error(&mongodb::error::ErrorKind::Command(error).into());
    }
    advance(Duration::from_millis(45)).await;
    timer.finish(&Ok(()));
    assert!(logs.0.lock().unwrap().is_empty());
    drop(timer);
    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert_eq!(text.lines().count(), 1);
    assert!(!text.contains("private"));
    for expected in [
        "outcome=\"committed\"",
        "total_us=100000",
        "prepare_fleet_log_us=1000",
        "agent_writes_us=2000",
        "platform_guard_us=3000",
        "adoption_us=4000",
        "backoff_us=13000",
        "member_admission_us=15000",
        "transaction_us=17000",
        "reconciliation_us=45000",
        "attempts=2",
        "write_conflicts=1",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

#[tokio::test(start_paused = true)]
async fn first_bind_rejection_survives_rollback_and_is_scoped_to_one_command() {
    let (logs, _guard) = capture();
    let (claim, event) = fixture();
    let command = claim.command_id.as_str();
    for (deadline, reason) in [
        ("2099-01-01T00:00:00Z", InterruptBindReject::ManagerMember),
        ("2000-01-01T00:00:00Z", InterruptBindReject::QueueExpired),
    ] {
        InterruptBindReject::observe(command, deadline, async {
            let (_, mut timer) = classify_write_admission(Some(&claim), Some(&event));
            timer.enter(Stage::Transaction);
            assert_eq!(InterruptBindReject::first(command), None);
            reason.record();
            let first = InterruptBindReject::first(command).unwrap();
            assert_eq!(first.0, reason);
            assert_eq!(first.1 < 0, reason == InterruptBindReject::QueueExpired);
            assert_eq!(InterruptBindReject::first("other-command"), None);
            advance(Duration::from_secs(2)).await;
            InterruptBindReject::Publication.record();
            assert_eq!(InterruptBindReject::first(command), Some(first));
            timer.finish(&Err::<(), _>(SandboxStoreError::Conflict));
            drop(timer);
            let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
            let line = text.lines().last().unwrap();
            assert!(
                line.contains(&format!("bind_reject_at={reason:?}")),
                "{line}"
            );
            assert!(
                line.contains(&format!("queue_remaining_ms={}", first.1)),
                "{line}"
            );
            assert!(!line.contains("private"));
        })
        .await;
        assert_eq!(InterruptBindReject::first(command), None);
    }
    assert_eq!(
        logs.0
            .lock()
            .unwrap()
            .iter()
            .filter(|&&byte| byte == b'\n')
            .count(),
        2
    );
}

#[tokio::test(start_paused = true)]
async fn ordinary_mutations_unclaimed_interrupts_and_fast_success_are_silent() {
    let (logs, _guard) = capture();
    let (claim, mut event) = fixture();
    assert_eq!(
        classify_write_admission(None, Some(&event)).0,
        "agent_conversation"
    );
    assert_eq!(
        classify_write_admission(Some(&claim), None).0,
        "agent_conversation"
    );
    let (_, mut timer) = classify_write_admission(Some(&claim), Some(&event));
    advance(SLOW - Duration::from_millis(1)).await;
    timer.finish(&Ok(()));
    drop(timer);
    if let AgentLogKind::OperationDeliveryChanged { operation, .. } = &mut event {
        *operation = AgentOperationKind::Steer;
    }
    assert_eq!(
        classify_write_admission(Some(&claim), Some(&event)).0,
        "agent_conversation"
    );
    if let AgentLogKind::OperationDeliveryChanged {
        operation, state, ..
    } = &mut event
    {
        *operation = AgentOperationKind::Interrupt;
        *state = AgentOperationDelivery::WriteConfirmed;
    }
    assert_eq!(
        classify_write_admission(Some(&claim), Some(&event)).0,
        "agent_conversation"
    );
    assert!(logs.0.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn failed_and_cancelled_claims_preserve_last_stage_without_private_content() {
    let (logs, _guard) = capture();
    let (claim, event) = fixture();
    let _span = tracing::info_span!("request", input = "private-span").entered();
    let (_, mut timer) = classify_write_admission(Some(&claim), Some(&event));
    timer.enter(Stage::AgentWrites);
    advance(Duration::from_millis(9)).await;
    drop(timer);
    let (_, mut timer) = classify_write_admission(Some(&claim), Some(&event));
    timer.enter(Stage::Transaction);
    timer.finish(&Err::<(), _>(SandboxStoreError::Unavailable(
        "private-content".into(),
    )));
    drop(timer);
    let (_, mut timer) = classify_write_admission(Some(&claim), Some(&event));
    timer.enter(Stage::Transaction);
    timer.finish(&Err::<(), _>(SandboxStoreError::Conflict));
    drop(timer);
    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert_eq!(text.lines().count(), 3);
    assert!(text.contains("outcome=\"conflict\" last_stage=Transaction"));
    assert!(text.contains("outcome=\"cancelled\" last_stage=AgentWrites"));
    assert!(text.contains("agent_writes_us=9000"));
    assert!(text.contains("outcome=\"unavailable\" last_stage=Transaction"));
    assert!(!text.contains("private"));
}
