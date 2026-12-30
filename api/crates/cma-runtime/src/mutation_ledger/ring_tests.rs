use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use cma_runtime_wire::wire::v4::MutationRefusal;
use rusqlite::{params, Connection, OpenFlags};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::tests::Fixture;
use super::*;

fn slot(id: &str) -> MutationScope {
    MutationScope::AgentSlot {
        workspace: "workspace".into(),
        slot: id.into(),
    }
}

fn workspace() -> MutationScope {
    MutationScope::Workspace {
        workspace: "workspace".into(),
    }
}

pub(super) fn mutation(scope: MutationScope, origin: u64, action: &'static str) -> Mutation {
    let key = scope.key().unwrap();
    Mutation {
        scope,
        action,
        rt_op_id: format!("{:x}", Sha256::digest(format!("{key}:{action}:{origin}"))),
        originating_fence: origin,
        fingerprint: Sha256::digest(format!("immutable request {origin}")).into(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Runtime {
            boot_id: "a".repeat(32),
        },
        historical_workspace: None,
        historical_worktree: None,
    }
}

fn outcome(number: u64) -> MutationOutcome {
    if number.is_multiple_of(5) {
        MutationOutcome::Failed {
            code: "synthetic_failure".into(),
            detail: format!("failure {number}"),
        }
    } else {
        MutationOutcome::Completed {
            receipt: json!({"reply": number}),
        }
    }
}

async fn permit(ledger: &Ledger, fence: u64, mutation: Mutation) -> MutationPermit {
    ledger
        .admit_mutation(fence, mutation)
        .await
        .unwrap()
        .unwrap()
}

pub(super) async fn admit_started(
    ledger: &Ledger,
    fence: u64,
    mutation: Mutation,
) -> MutationPermit {
    let permit = ledger
        .admit_mutation(fence, mutation)
        .await
        .unwrap()
        .unwrap();
    ledger.begin_mutation(&permit).await.unwrap().unwrap();
    permit
}

pub(super) async fn complete_effect(
    ledger: &Ledger,
    permit: &MutationPermit,
    receipt: serde_json::Value,
) {
    ledger
        .finish_mutation(permit, MutationOutcome::Completed { receipt })
        .await
        .unwrap()
        .unwrap();
}

async fn complete(ledger: &Ledger, scope: MutationScope, fence: u64, origin: u64) {
    let permit = permit(ledger, fence, mutation(scope, origin, "mutate")).await;
    assert!(matches!(
        ledger.begin_mutation(&permit).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    ledger
        .finish_mutation(&permit, outcome(origin))
        .await
        .unwrap()
        .unwrap();
}

fn inspect(fixture: &Fixture) -> Connection {
    let db = Connection::open_with_flags(
        fixture.database().join("ledger.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .unwrap();
    assert_eq!(
        db.pragma_query_value::<i64, _>(None, "auto_vacuum", |r| r.get(0))
            .unwrap(),
        2
    );
    db
}

fn ranks(db: &Connection, scope: &MutationScope) -> (i64, i64, i64, i64) {
    db.query_row(
        "SELECT count(*),min(terminal_rank),max(terminal_rank),sum(state=3)
         FROM mutation_receipts WHERE scope=? AND terminal_rank IS NOT NULL",
        [scope.key().unwrap()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .unwrap()
}

#[tokio::test]
async fn v4_ring_keeps_latest_256_terminal_per_slot_after_10k() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    for n in 1..=5_000 {
        for scope in [slot("a"), slot("b")] {
            complete(&ledger, scope, n, n).await;
        }
        if n.is_multiple_of(256) {
            ledger.reclaim_receipt_pages().await.unwrap();
        }
    }
    ledger.reclaim_receipt_pages().await.unwrap();
    let cma_runtime_wire::runtime_ledger_status::RuntimeLedgerStatus::Indexed { counters } =
        ledger.observation().await.unwrap()
    else {
        panic!("live ledger must report its SQLite counters");
    };
    assert_eq!(counters.receipt_scopes, 2);
    assert_eq!(counters.operations, 512);
    assert_eq!(counters.terminal, 512);
    assert_eq!(counters.max_terminal_per_scope, 256);
    assert_eq!(
        (counters.admitted, counters.started, counters.indeterminate),
        (0, 0, 0)
    );
    ledger.close().await.unwrap();
    let db = inspect(&fixture);
    for scope in [slot("a"), slot("b")] {
        assert_eq!(ranks(&db, &scope), (256, 4_745, 5_000, 52));
    }
    let database_bytes: u64 = std::fs::read_dir(fixture.database())
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("ledger.sqlite3")
        })
        .map(|entry| entry.metadata().unwrap().len())
        .sum();
    assert!(database_bytes < 4 * 1024 * 1024, "{database_bytes} bytes");
    drop(db);
    let ledger = fixture.open(false).await;
    for (scope, number) in [(slot("a"), 4_745), (slot("b"), 5_000)] {
        let replay = permit(&ledger, 5_001, mutation(scope, number, "mutate")).await;
        match ledger.begin_mutation(&replay).await.unwrap().unwrap() {
            MutationEntry::Settled(receipt) => assert_eq!(receipt, outcome(number)),
            entry => panic!("expected retained terminal, got {entry:?}"),
        }
    }
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn v4_ring_survives_100k_without_ledger_exhaustion() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    // Keep the production transactions and real SQLite file in this logical
    // exhaustion test. The 10k and fault tests retain the production sync policy.
    ledger
        .storage
        .call(|db| {
            db.pragma_update(None, "synchronous", "OFF").unwrap();
            Ok(())
        })
        .await
        .unwrap();

    for n in 1..=100_000 {
        complete(&ledger, slot("a"), n, n).await;
        if n.is_multiple_of(1_024) {
            ledger.reclaim_receipt_pages().await.unwrap();
        }
    }
    ledger.close().await.unwrap();
    let db = inspect(&fixture);
    assert_eq!(ranks(&db, &slot("a")), (256, 99_745, 100_000, 52));
    assert_eq!(
        db.query_row("SELECT count(*) FROM mutation_origins", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM mutation_scopes", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn v4_ring_retains_started_and_indeterminate() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    let scope = slot("a");
    let started = mutation(scope.clone(), 1, "mutate");
    let indeterminate = mutation(scope.clone(), 2, "mutate");
    let late = mutation(scope.clone(), 3, "mutate");
    let unknown = MutationOutcome::Indeterminate {
        code: "unknown_effect".into(),
        detail: "inspect the physical state".into(),
    };
    let entry = permit(&ledger, 3, started.clone()).await;
    assert!(matches!(
        ledger.begin_mutation(&entry).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    let entry = permit(&ledger, 3, indeterminate.clone()).await;
    ledger.begin_mutation(&entry).await.unwrap().unwrap();
    ledger
        .finish_mutation(&entry, unknown)
        .await
        .unwrap()
        .unwrap();
    let late_permit = permit(&ledger, 3, late.clone()).await;
    ledger.begin_mutation(&late_permit).await.unwrap().unwrap();

    for n in 4..=300 {
        complete(&ledger, scope.clone(), n, n).await;
    }
    let late_id = late.rt_op_id.clone();
    let late = permit(&ledger, 300, late).await;
    ledger
        .finish_mutation(&late, outcome(3))
        .await
        .unwrap()
        .unwrap();
    ledger.close().await.unwrap();
    let db = inspect(&fixture);
    let receipts: (i64, i64, i64) = db
        .query_row(
            "SELECT count(*),sum(state=1),sum(state=4) FROM mutation_receipts WHERE scope=?",
            [scope.key().unwrap()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(receipts, (258, 1, 1));
    let rank: i64 = db
        .query_row(
            "SELECT terminal_rank FROM mutation_receipts WHERE scope=? AND operation=?",
            params![scope.key().unwrap(), late_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rank, 298, "completion order must win over admission order");
    drop(db);
    let ledger = fixture.open(false).await;
    let started = permit(&ledger, 301, started).await;
    assert!(matches!(
        ledger.begin_mutation(&started).await.unwrap().unwrap(),
        MutationEntry::Started
    ));
    let indeterminate = permit(&ledger, 301, indeterminate).await;
    assert!(matches!(
        ledger.begin_mutation(&indeterminate).await.unwrap().unwrap(),
        MutationEntry::Settled(MutationOutcome::Indeterminate { code, .. }) if code == "unknown_effect"
    ));
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn v4_ring_rejects_evicted_replay_without_effect() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    let scope = slot("a");
    let original = mutation(scope.clone(), 1, "mutate");
    let effect_count = Arc::new(AtomicUsize::new(0));
    let first = permit(&ledger, 1, original.clone()).await;
    ledger.begin_mutation(&first).await.unwrap().unwrap();
    let counter = Arc::clone(&effect_count);
    ledger
        .publish_mutation(&first, move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
    ledger
        .finish_mutation(&first, outcome(1))
        .await
        .unwrap()
        .unwrap();
    for n in 2..=257 {
        complete(&ledger, scope.clone(), n, n).await;
    }
    ledger.close().await.unwrap();
    let ledger = fixture.open(false).await;
    for fence in [257, 258] {
        let attempt = ledger.admit_mutation(fence, original.clone()).await;
        if let Ok(Ok(ref permit)) = attempt {
            let counter = Arc::clone(&effect_count);
            ledger.begin_mutation(permit).await.unwrap().unwrap();
            ledger
                .publish_mutation(permit, move || {
                    counter.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
                .await
                .unwrap()
                .unwrap();
        }
        assert_eq!(
            attempt.unwrap_err().code,
            "runtime_mutation_receipt_evicted"
        );
    }
    assert_eq!(effect_count.load(Ordering::SeqCst), 1);
    let latest = permit(&ledger, 257, mutation(scope.clone(), 257, "mutate")).await;
    assert!(
        matches!(ledger.begin_mutation(&latest).await.unwrap().unwrap(), MutationEntry::Settled(receipt) if receipt == outcome(257))
    );
    complete(&ledger, scope, 258, 258).await;
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn v4_fence_checks_aba_before_reading_the_receipt() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    let scope = slot("a");
    complete(&ledger, scope.clone(), 10, 10).await;
    complete(&ledger, scope.clone(), 12, 12).await;
    let original = mutation(scope.clone(), 10, "mutate");
    let mismatch = Mutation {
        fingerprint: [0; 32],
        ..original.clone()
    };
    assert_eq!(
        ledger.check_mutation_fence(10, &mismatch).await.unwrap(),
        Err(MutationRefusal::StaleFence { current_fence: 12 })
    );
    ledger
        .check_mutation_fence(50, &mismatch)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        ledger
            .admit_mutation(10, mismatch.clone())
            .await
            .unwrap()
            .unwrap_err(),
        MutationRefusal::StaleFence { current_fence: 12 }
    );
    assert_eq!(
        ledger.admit_mutation(12, mismatch).await.unwrap_err().code,
        "runtime_mutation_replay_mismatch"
    );
    let original = permit(&ledger, 12, original).await;
    assert!(
        matches!(ledger.begin_mutation(&original).await.unwrap().unwrap(), MutationEntry::Settled(receipt) if receipt == outcome(10))
    );
    let running = permit(&ledger, 13, mutation(scope, 13, "mutate")).await;
    ledger.begin_mutation(&running).await.unwrap().unwrap();
    let mut deletion = mutation(workspace(), 1, "remove");
    deletion.descendants = Descendants::Invalidate;
    let delete = permit(&ledger, 1, deletion).await;
    assert_eq!(
        ledger
            .publish_mutation(&running, || -> Result<()> {
                panic!("superseded child must not publish")
            })
            .await
            .unwrap_err()
            .code,
        "runtime_mutation_parent_superseded"
    );
    ledger.begin_mutation(&delete).await.unwrap().unwrap();
    ledger
        .finish_mutation(&delete, outcome(1))
        .await
        .unwrap()
        .unwrap();
    let mut initialize = mutation(workspace(), 2, "initialize");
    initialize.descendants = Descendants::ActivateOnSuccess;
    let init = permit(&ledger, 2, initialize).await;
    ledger.begin_mutation(&init).await.unwrap().unwrap();
    ledger
        .finish_mutation(&init, outcome(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        ledger
            .finish_mutation(&running, outcome(13))
            .await
            .unwrap_err()
            .code,
        "runtime_mutation_parent_superseded"
    );
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn v4_1025th_admission_preserves_all_unresolved_rows() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    for n in 1..=1_025 {
        let permit = permit(&ledger, n, mutation(MutationScope::Sandbox, n, "stage")).await;
        assert!(matches!(
            ledger.begin_mutation(&permit).await.unwrap().unwrap(),
            MutationEntry::New
        ));
    }
    ledger.close().await.unwrap();
    let db = inspect(&fixture);
    let evidence: (i64, i64, i64) = db
        .query_row(
            "SELECT count(*),sum(state=1),count(terminal_rank) FROM mutation_receipts",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(evidence, (1_025, 1_025, 0));
}

#[tokio::test]
async fn v4_retained_receipt_uses_the_serialized_origin_key_and_current_fence() {
    use cma_runtime_wire::agent::AgentSlot;
    use cma_runtime_wire::wire::v4::PurgeAgentSlotReceipt;
    use cma_runtime_wire::wire::FencedReceipt;

    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    // DeterministicKeyTree::new("slot-a", "op-1", 1).supervisor_operation_key("purge_slot").
    let id = "f7a7693378f21d935ca881cbefe0d7f6f5a821e828bc0f9ac185cd9cb3e6484b";
    let request = Mutation {
        rt_op_id: id.into(),
        ..mutation(slot("slot-a"), 1, "purge_slot")
    };
    let receipt = PurgeAgentSlotReceipt {
        rt_op_id: id.into(),
        slot: AgentSlot::new("slot-a"),
    };
    let admitted = permit(&ledger, 1, request.clone()).await;
    ledger.begin_mutation(&admitted).await.unwrap().unwrap();
    ledger
        .finish_mutation(
            &admitted,
            MutationOutcome::Completed {
                receipt: serde_json::to_value(&receipt).unwrap(),
            },
        )
        .await
        .unwrap()
        .unwrap();

    let scope = request.scope.clone();
    let takeover = permit(&ledger, 2, request).await;
    assert_eq!(takeover.scope(), &scope);
    assert_eq!(
        ledger.begin_mutation(&admitted).await.unwrap().unwrap_err(),
        MutationRefusal::StaleFence { current_fence: 2 }
    );
    let MutationEntry::Settled(MutationOutcome::Completed { receipt: retained }) =
        ledger.begin_mutation(&takeover).await.unwrap().unwrap()
    else {
        panic!("missing receipt");
    };
    let envelope = FencedReceipt::new(
        takeover.accepted_fence(),
        serde_json::from_value::<PurgeAgentSlotReceipt>(retained).unwrap(),
    );
    assert_eq!(envelope, FencedReceipt::new(2, receipt));
    ledger.close().await.unwrap();
}

#[tokio::test]
async fn v4_replay_retains_first_rank_after_a_later_admission() {
    let fixture = Fixture::new();
    let ledger = fixture.open(true).await;
    let scope = slot("rank");
    let first = mutation(scope.clone(), 1, "mutate");
    let second = mutation(scope, 2, "mutate");
    let first_permit = permit(&ledger, 1, first.clone()).await;
    let second_permit = permit(&ledger, 2, second).await;
    assert_eq!(first_permit.admission_rank, 1);
    assert_eq!(second_permit.admission_rank, 2);

    let first_replay = permit(&ledger, 2, first).await;
    assert_eq!(first_replay.admission_rank, 1);
    assert_eq!(first_replay.accepted_fence(), 2);
    assert!(matches!(
        ledger.begin_mutation(&first_replay).await.unwrap().unwrap(),
        MutationEntry::New,
    ));
    ledger.close().await.unwrap();
}
