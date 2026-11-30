use super::tests::{add, close, remove, Fixture};
use super::*;
use crate::mutation_journal::{Record, Status, Subject};
use layer3_adapter::{
    wire::AgentCloseReceipt, AgentCloseRequest, AgentSlot, WorktreeRemoveReceipt,
};

fn close_named(name: &str) -> Operation {
    Operation::close_agent(&AgentCloseRequest::new(
        format!("agent:{name}:close:v1"),
        AgentSlot::new(name),
    ))
}
fn receipt(operation: &Operation) -> AgentCloseReceipt {
    let Subject::CloseAgent { agent_id } = &operation.subject else {
        panic!("close")
    };
    AgentCloseReceipt {
        operation_id: operation.operation_id.clone(),
        request_sha256: operation.request_sha256.clone(),
        agent_id: AgentSlot::new(agent_id),
    }
}
async fn counts(ledger: &Ledger) -> (i64, i64, i64, i64) {
    ledger
        .storage
        .call(|db| {
            Ok(db
                .query_row(
                    "SELECT reserved,operations,terminal,authority FROM accounting",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .unwrap())
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn admission_start_outcome_and_exact_replay_are_distinct_durable_boundaries() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    assert!(ledger.begin(close()).await.is_err());
    ledger.admit(1, vec![close()]).await.unwrap();
    assert_eq!(counts(&ledger).await, (0, 1, 0, 1));
    ledger.close().await.unwrap();
    let ledger = fixture.open(false).await;
    let entry = ledger.begin(close()).await.unwrap();
    assert!(entry.new);
    assert_eq!(entry.record.status(), Status::Started);
    ledger.close().await.unwrap();
    let ledger = fixture.open(false).await;
    let entry = ledger.begin(close()).await.unwrap();
    assert!(!entry.new);
    let terminal = entry.record.completed(&receipt(&close())).unwrap();
    ledger.finish(terminal.clone()).await.unwrap();
    ledger.finish(terminal).await.unwrap(); // Lost reply: counters do not move twice.
    assert_eq!(counts(&ledger).await, (0, 1, 1, 1));
    ledger.close().await.unwrap();
    let ledger = fixture.open(false).await;
    ledger.admit(2, vec![close()]).await.unwrap();
    let replay = ledger.begin(close()).await.unwrap();
    assert_eq!(
        replay.record.receipt::<AgentCloseReceipt>().unwrap(),
        receipt(&close())
    );
    let failed = Record::started(&fixture.config, &close())
        .unwrap()
        .failed(&RuntimeError::rejected("different", "different"), false)
        .unwrap();
    assert!(ledger.finish(failed).await.is_err());
    assert_eq!(counts(&ledger).await, (0, 1, 1, 1));
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn historical_cleanup_and_exact_replay_survive_a_physical_reserve_hold() {
    let fixture = Fixture::new();
    let ledger = fixture.open_historical(true).await;
    ledger.admit(1, vec![add(0)]).await.unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(fixture.database().join("emergency.reserve"))
        .unwrap()
        .set_len(0)
        .unwrap();

    let before = counts(&ledger).await;
    assert_eq!(
        ledger
            .admit(1, vec![close_named("unknown")])
            .await
            .unwrap_err()
            .code,
        "mutation_ledger_storage_hold"
    );
    assert_eq!(counts(&ledger).await, before);
    ledger.admit(2, vec![remove()]).await.unwrap();
    let entry = ledger.begin(remove()).await.unwrap();
    let receipt = WorktreeRemoveReceipt {
        operation_id: remove().operation_id,
        request_sha256: remove().request_sha256,
        workspace: "workspace".into(),
        name: "agent".into(),
    };
    ledger
        .finish(entry.record.completed(&receipt).unwrap())
        .await
        .unwrap();
    ledger.admit(3, vec![remove()]).await.unwrap();
    let replay = ledger.begin(remove()).await.unwrap();
    assert_eq!(replay.record.status(), Status::Completed);
    assert_eq!(
        replay.record.receipt::<WorktreeRemoveReceipt>().unwrap(),
        receipt
    );
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn physical_write_failure_rolls_back_both_admissions() {
    use crate::ledger_storage::fault_vfs::{Event, Vfs};
    let fixture = Fixture::new();
    fixture.open(true).await.close().await.unwrap();
    let vfs = Vfs::new();
    let ledger = Ledger::open_fault_vfs(fixture.database(), fixture.config.clone(), vfs.name())
        .await
        .unwrap();
    let before = counts(&ledger).await;
    vfs.state.arm(Event::JournalWrite);
    let second = close_named("second");
    assert_eq!(
        ledger
            .admit(9, vec![close(), second.clone()])
            .await
            .unwrap_err()
            .code,
        "mutation_ledger_storage_hold"
    );
    assert!(vfs.state.events().contains(&Event::JournalWrite));
    assert_eq!(counts(&ledger).await, before);
    ledger.close().await.unwrap();
    let ledger = fixture.open(false).await;
    for operation in [close(), second] {
        assert_eq!(
            ledger.recovery_fence(operation.clone()).await.unwrap(),
            None
        );
        assert!(ledger.begin(operation).await.is_err());
    }
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn failures_and_indeterminate_outcomes_keep_exact_error_and_reject_bad_terminals() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    for (name, indeterminate) in [("failed", false), ("ambiguous", true)] {
        let operation = close_named(name);
        ledger.admit(1, vec![operation.clone()]).await.unwrap();
        let entry = ledger.begin(operation.clone()).await.unwrap();
        assert!(entry
            .record
            .clone()
            .failed(&RuntimeError::unavailable("retry", "retry"), false)
            .is_err());
        let code = if indeterminate {
            "agent_close_outcome_unknown"
        } else {
            "close_refused"
        };
        let error = RuntimeError::rejected(code, "exact retained explanation");
        ledger
            .finish(entry.record.failed(&error, indeterminate).unwrap())
            .await
            .unwrap();
        ledger
            .admit(u64::MAX, vec![operation.clone()])
            .await
            .unwrap();
        let replay = ledger
            .begin(operation)
            .await
            .unwrap()
            .record
            .error()
            .unwrap();
        assert_eq!(
            (replay.code, replay.detail, replay.retryable),
            (error.code, error.detail, false)
        );
    }
    ledger.admit(1, vec![close()]).await.unwrap();
    let entry = ledger.begin(close()).await.unwrap();
    let malformed = entry
        .record
        .completed(&serde_json::json!({"wrong":true}))
        .unwrap();
    assert!(ledger.finish(malformed).await.is_err());
    assert_eq!(
        ledger.begin(close()).await.unwrap().record.status(),
        Status::Started
    );
    ledger
        .storage
        .call(|db| {
            assert!(db
                .execute("UPDATE operations SET status=2 WHERE status=1", [])
                .is_err());
            assert!(db
                .execute("UPDATE operations SET status=0 WHERE status=1", [])
                .is_err());
            assert!(db
                .execute("UPDATE operations SET record=x'7b' WHERE status=1", [])
                .is_err());
            Ok(())
        })
        .await
        .unwrap();
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn outstanding_admission_1025_preserves_pending_rows_and_exact_replay() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    for i in 0..1024 {
        ledger
            .admit(1, vec![close_named(&format!("entry-{i}"))])
            .await
            .unwrap();
    }
    ledger.admit(8, vec![close()]).await.unwrap();
    assert_eq!(ledger.snapshot().await.unwrap().pending, 1_025);
    let record = ledger.begin(close()).await.unwrap().record;
    assert_eq!(record.status(), Status::Started);
    ledger
        .finish(record.completed(&receipt(&close())).unwrap())
        .await
        .unwrap();
    ledger.close().await.unwrap();

    let ledger = fixture.open(false).await;
    assert_eq!(ledger.snapshot().await.unwrap().pending, 1_024);
    ledger.admit(9, vec![close()]).await.unwrap();
    let replay = ledger.begin(close()).await.unwrap();
    assert!(!replay.new);
    assert_eq!(
        replay.record.receipt::<AgentCloseReceipt>().unwrap(),
        receipt(&close())
    );
    let first = ledger.begin(close_named("entry-0")).await.unwrap();
    assert!(first.new);
    assert_eq!(first.record.status(), Status::Started);
    ledger.close().await.unwrap();
}
