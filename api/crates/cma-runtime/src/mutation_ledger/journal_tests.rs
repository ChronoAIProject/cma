use super::ring_tests::{admit_started, complete_effect};
use super::tests::{add, close, remove, Fixture};
use super::*;
use crate::mutation_journal::HistoricalAgentRemoval;
use crate::mutation_journal::{Record, Status, Subject};
use cma_runtime_wire::agent::{AgentCloseRequest, AgentSlot};
use cma_runtime_wire::workspace::WorktreeRemoveReceipt;

fn close_named(name: &str) -> Operation {
    Operation::close_agent(&AgentCloseRequest::new(
        format!("agent:{name}:close:v1"),
        AgentSlot::new(name),
    ))
}
fn receipt(operation: &Operation) -> HistoricalAgentRemoval {
    let Subject::CloseAgent { agent_id } = &operation.subject else {
        panic!("close")
    };
    HistoricalAgentRemoval {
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
        replay.record.receipt::<HistoricalAgentRemoval>().unwrap(),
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
        replay.record.receipt::<HistoricalAgentRemoval>().unwrap(),
        receipt(&close())
    );
    let first = ledger.begin(close_named("entry-0")).await.unwrap();
    assert!(first.new);
    assert_eq!(first.record.status(), Status::Started);
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn bootstrap_and_batch_reexecute_only_with_a_new_boot_and_higher_fence() {
    use crate::mutation_ledger::{ring_tests::mutation, MutationEntry, MutationLifetime};
    use cma_runtime_wire::wire::v4::MutationRefusal;

    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    let mut previous = Vec::new();
    for (fence, action) in [(1, "bootstrap"), (2, "restore_and_reopen_batch")] {
        let effect = mutation(MutationScope::Sandbox, fence, action);
        let permit = admit_started(&ledger, fence, effect.clone()).await;
        complete_effect(&ledger, &permit, serde_json::json!({"boot": "previous"})).await;
        previous.push((effect, permit));
    }
    ledger.close().await.unwrap();

    let ledger = fixture.open(false).await;
    let mut bootstrap = previous[0].0.clone();
    bootstrap.lifetime = MutationLifetime::Runtime {
        boot_id: "b".repeat(32),
    };
    assert_eq!(
        ledger
            .admit_mutation(2, bootstrap.clone())
            .await
            .unwrap_err()
            .code,
        "runtime_mutation_runtime_changed"
    );
    for (fence, (mut effect, old)) in (3..).zip(previous) {
        effect.lifetime = MutationLifetime::Runtime {
            boot_id: "b".repeat(32),
        };
        let permit = ledger
            .admit_mutation(fence, effect.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            ledger.begin_mutation(&permit).await.unwrap().unwrap(),
            MutationEntry::New
        ));
        assert_eq!(
            ledger.begin_mutation(&old).await.unwrap().unwrap_err(),
            MutationRefusal::StaleFence {
                current_fence: fence
            }
        );
        let receipt = serde_json::json!({"boot": "successor"});
        complete_effect(&ledger, &permit, receipt.clone()).await;
        let replay = ledger.admit_mutation(fence, effect).await.unwrap().unwrap();
        assert!(matches!(
            ledger.begin_mutation(&replay).await.unwrap().unwrap(),
            MutationEntry::Settled(MutationOutcome::Completed { receipt: observed }) if observed == receipt
        ));
    }
}

#[tokio::test]
async fn receiver_reexecution_preserves_unresolved_states_and_checks_reserve() {
    use crate::mutation_ledger::{ring_tests::mutation, MutationEntry, MutationLifetime};

    for action in ["bootstrap", "restore_and_reopen_batch"] {
        let fixture = Fixture::new();
        let ledger = fixture.open(true).await;
        let mut effects = Vec::new();
        for state in 0..=4u64 {
            let fence = state + 1;
            let effect = mutation(MutationScope::Sandbox, fence, action);
            let permit = ledger
                .admit_mutation(fence, effect.clone())
                .await
                .unwrap()
                .unwrap();
            if state > 0 {
                ledger.begin_mutation(&permit).await.unwrap().unwrap();
            }
            let terminal = match state {
                2 => Some(MutationOutcome::Completed {
                    receipt: serde_json::json!({"previous": true}),
                }),
                3 => Some(MutationOutcome::Failed {
                    code: "failed".into(),
                    detail: "fixture".into(),
                }),
                4 => Some(MutationOutcome::Indeterminate {
                    code: "uncertain".into(),
                    detail: "fixture".into(),
                }),
                _ => None,
            };
            if let Some(terminal) = terminal {
                ledger
                    .finish_mutation(&permit, terminal)
                    .await
                    .unwrap()
                    .unwrap();
            }
            effects.push(effect);
        }
        ledger.close().await.unwrap();

        let ledger = fixture.open(false).await;
        let reserve = fixture.database().join("emergency.reserve");
        let reserved_bytes = std::fs::read(&reserve).unwrap();
        std::fs::write(&reserve, []).unwrap();
        let before = ledger.snapshot().await.unwrap();
        for (state, effect) in effects.iter().enumerate() {
            let mut rebind = effect.clone();
            rebind.lifetime = MutationLifetime::Runtime {
                boot_id: "b".repeat(32),
            };
            let error = ledger.admit_mutation(6, rebind).await.unwrap_err();
            if state == 4 {
                assert_eq!(error.code, "runtime_mutation_outcome_unknown", "{action}");
            } else {
                assert_eq!(
                    error.code, "mutation_ledger_storage_hold",
                    "{action}, state {state}"
                );
            }
        }
        assert_eq!(ledger.snapshot().await.unwrap(), before);
        std::fs::write(&reserve, reserved_bytes).unwrap();

        for (state, effect) in effects.into_iter().enumerate() {
            let mut rebind = effect.clone();
            rebind.lifetime = MutationLifetime::Runtime {
                boot_id: "b".repeat(32),
            };
            let fence = state as u64 + 6;
            if state == 4 {
                assert_eq!(
                    ledger.admit_mutation(fence, rebind).await.unwrap_err().code,
                    "runtime_mutation_outcome_unknown"
                );
                let original = ledger.admit_mutation(fence, effect).await.unwrap().unwrap();
                assert!(
                    matches!(ledger.begin_mutation(&original).await.unwrap().unwrap(),
                    MutationEntry::Settled(MutationOutcome::Indeterminate { code, .. })
                        if code == "uncertain")
                );
            } else {
                let accepted = ledger.admit_mutation(fence, rebind).await.unwrap().unwrap();
                let entry = ledger.begin_mutation(&accepted).await.unwrap().unwrap();
                assert!(
                    if state == 1 {
                        matches!(entry, MutationEntry::Started)
                    } else {
                        matches!(entry, MutationEntry::New)
                    },
                    "{action}, state {state}"
                );
                complete_effect(&ledger, &accepted, serde_json::json!({"successor": true})).await;
            }
        }
        ledger.close().await.unwrap();
    }
}

#[tokio::test]
async fn receiver_reexecution_keeps_256_distinct_terminal_receipts_across_rank_gaps() {
    use crate::mutation_ledger::{ring_tests::mutation, MutationEntry, MutationLifetime};

    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    let scope = MutationScope::Sandbox;
    let oldest = mutation(scope.clone(), 1, "bootstrap");
    let latest = mutation(scope.clone(), 256, "bootstrap");
    for fence in 1..=256 {
        let permit =
            admit_started(&ledger, fence, mutation(scope.clone(), fence, "bootstrap")).await;
        let result = if fence % 2 == 1 {
            MutationOutcome::Failed {
                code: "failed".into(),
                detail: "fixture".into(),
            }
        } else {
            MutationOutcome::Completed {
                receipt: serde_json::json!({"fence": fence}),
            }
        };
        ledger
            .finish_mutation(&permit, result)
            .await
            .unwrap()
            .unwrap();
    }
    ledger.close().await.unwrap();

    let ledger = fixture.open(false).await;
    for fence in 257..=260u64 {
        let successor = Mutation {
            lifetime: MutationLifetime::Runtime {
                boot_id: format!("{fence:032x}"),
            },
            ..latest.clone()
        };
        let permit = admit_started(&ledger, fence, successor).await;
        complete_effect(&ledger, &permit, serde_json::json!({"fence": fence})).await;
    }
    ledger.close().await.unwrap();

    let ledger = fixture.open(false).await;
    let oldest = ledger.admit_mutation(260, oldest).await.unwrap().unwrap();
    assert!(matches!(
        ledger.begin_mutation(&oldest).await.unwrap().unwrap(),
        MutationEntry::Settled(MutationOutcome::Failed { .. })
    ));
    let count: i64 = ledger
        .storage
        .call(|db| {
            db.query_row(
                "SELECT count(*) FROM mutation_receipts WHERE terminal_rank IS NOT NULL",
                [],
                |row| row.get(0),
            )
            .map_err(|_| invalid())
        })
        .await
        .unwrap();
    assert_eq!(count, 256);
}

#[test]
fn receiver_update_clears_terminal_evidence_after_reservation() {
    use rusqlite::{params, Connection};

    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("schema.sql")).unwrap();
    db.execute(
        "INSERT INTO mutation_scopes(scope,current_fence) VALUES('scope',?)",
        [1_u64.to_be_bytes()],
    )
    .unwrap();
    let old = "a".repeat(32);
    let next = "b".repeat(32);
    let target = "1".repeat(64);
    let neighbor = "2".repeat(64);
    for (rank, operation) in [(1, &target), (2, &neighbor)] {
        db.execute(
            "INSERT INTO mutation_receipts
             (scope,operation,action,origin,fingerprint,sandbox_barrier,workspace_barrier,
              generation,boot_id,admission_rank,descendants,state,terminal_rank,outcome)
             VALUES ('scope',?,'bootstrap',?,zeroblob(32),0,0,?,?,?,0,3,?,X'0102')",
            params![
                operation,
                1_u64.to_be_bytes(),
                5_u64.to_be_bytes(),
                old,
                rank,
                rank
            ],
        )
        .unwrap();
    }
    let receipt = |operation: &str| {
        db.query_row(
            "SELECT generation,boot_id,state,terminal_rank,outcome FROM mutation_receipts
             WHERE scope='scope' AND operation=?",
            [operation],
            |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<Vec<u8>>>(4)?,
                ))
            },
        )
        .unwrap()
    };
    let prior = receipt(&target);
    let other = receipt(&neighbor);
    let generation = 6_u64.to_be_bytes();
    let binding = (generation.as_slice(), Some(next.as_str()));
    let refused =
        fence::rebind_receiver(&db, "scope", &target, binding, 3, || Err(storage_error()));
    assert_eq!(refused.unwrap_err().code, "mutation_ledger_storage_hold");
    assert_eq!(receipt(&target), prior);
    let mut reserved = false;
    fence::rebind_receiver(&db, "scope", &target, binding, 3, || {
        assert_eq!(receipt(&target), prior);
        reserved = true;
        Ok(())
    })
    .unwrap();
    assert!(reserved);
    assert_eq!(receipt(&target), (generation.to_vec(), next, 0, None, None));
    assert_eq!(receipt(&neighbor), other);
}
