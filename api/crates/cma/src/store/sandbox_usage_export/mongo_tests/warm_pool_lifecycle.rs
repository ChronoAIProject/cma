use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::worker::fenced_timeout::{constructed, Confirmed};
use crate::store::native_prepared::tests::billing_fixture::BillingAdoption;
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{SandboxTransaction, SandboxTransactionStore};
use layer2_core::sandbox::SandboxCheckpointRef;
use layer2_core::sandbox_usage::{timestamp, UsageEventKind};
use std::time::Duration;

#[path = "warm_pool_lifecycle/evidence.rs"]
mod evidence;
use evidence::{assert_chain, project, quantities, wire_quantities};

const OWNER: &str = "6312475b-20b8-4b68-aecd-abe5b264c456";
const STOP: &str = "2026-09-05T00:02:25Z";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn warm_pool_full_lifecycle_usage_continuity() {
    constructed(|| verify_lifecycle(25, 500, "warm-pool-full-lifecycle")).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn warm_pool_full_lifecycle_usage_continuity_retains_disk_after_compute() {
    constructed(|| verify_lifecycle(40, 575, "warm-pool-full-lifecycle-late-disk")).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn warm_pool_full_lifecycle_usage_continuity_holds_a_real_gap() {
    let fixture = lifecycle_fixture().await;
    let mut parent = constructed(|| adopt(&fixture)).await;
    let capture = fixture.capture();
    checkpoint(&fixture, &parent, MINUTE).await;
    let before = assert_chain(&fixture, &parent).await;
    project(&fixture, &parent, &before).await;
    let outbox = fixture.count(OUTBOX).await;

    // Simulate a historical writer that committed a parent without its usage observation.
    let previous = parent.revision;
    parent.revision += 1;
    parent.updated_at = MINUTE.into();
    let updated = fixture
        .store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str(), "revision": i64::try_from(previous).unwrap()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()},
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);

    let request = retirement(&parent);
    assert!(matches!(
        constructed(|| fixture.store.seal_retirement_with_wake(&request, |_, _| {}))
            .await
            .unwrap(),
        RetirementOutcome::Sealed(_)
    ));
    let first_held = before.last().unwrap().revision + 1;
    let id = source_id(&parent, first_held);
    for _ in 0..2 {
        assert!(!capture.project_one(&id, now()).await.unwrap());
    }
    let held = fixture
        .db
        .collection::<Document>(CAPTURES)
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(held.get_str("projection_hold").unwrap(), "source_gap");
    assert!(!held.get_bool("complete").unwrap());
    assert_eq!(fixture.count(OUTBOX).await, outbox);
    let frozen = events(&fixture, parent.id.as_str()).await;
    continuity::write_allocated_fixture("warm-pool-real-gap-held", &frozen, &[]);
    if let Some(directory) = std::env::var_os("CMA_USAGE_CONTINUITY_FIXTURE_DIR") {
        let path = std::path::PathBuf::from(directory).join("warm-pool-real-gap-held/hold.json");
        let hold = serde_json::json!({
            "first_held_source_revision": first_held,
            "projection_hold": "source_gap",
            "requests_after_gap": 0,
        });
        std::fs::write(path, serde_json::to_vec_pretty(&hold).unwrap()).unwrap();
    }
    fixture.db.drop().await.unwrap();
}

async fn lifecycle_fixture() -> Fixture {
    let mut fixture = allocated_fixture().await;
    let mut enabled = config();
    enabled.completeness_enabled = true;
    fixture.store = fixture
        .store
        .clone()
        .with_usage_capture(Some(enabled))
        .await
        .unwrap();
    fixture
}

async fn adopt(fixture: &Fixture) -> Sandbox {
    let adoption = constructed(|| BillingAdoption::claim(&fixture.store, OWNER)).await;
    let created = assert_chain(fixture, &adoption.parent).await;
    assert_eq!(created[0].kind, UsageEventKind::Created);
    assert_eq!(
        constructed(|| adoption.publish(&fixture.store, NOW)).await,
        Confirmed::Applied(())
    );
    let active = adoption.assert_ready(&fixture.store).await;
    let before = assert_chain(fixture, &active).await;
    assert_eq!(
        constructed(|| adoption.publish(&fixture.store, MINUTE)).await,
        Confirmed::Replayed(())
    );
    assert_eq!(assert_chain(fixture, &active).await, before);
    active
}

async fn verify_lifecycle(disk_seconds: u64, milli_credits: u64, case: &str) {
    let fixture = lifecycle_fixture().await;
    let mut parent = constructed(|| adopt(&fixture)).await;
    let runtime = parent.runtime.clone().unwrap();
    checkpoint(&fixture, &parent, MINUTE).await;
    let checkpointed = fixture.store.usage(&parent.id).await.unwrap();
    checkpoint(&fixture, &parent, MINUTE).await;
    assert_eq!(fixture.store.usage(&parent.id).await.unwrap(), checkpointed);
    let running = assert_chain(&fixture, &parent).await;
    assert!(running
        .iter()
        .any(|event| event.kind == UsageEventKind::Checkpoint
            && event.quantity == quantities(60, 60)));

    transition(
        &fixture,
        &mut parent,
        SandboxStatus::Pausing,
        MINUTE,
        |_| {},
    )
    .await;
    transition(
        &fixture,
        &mut parent,
        SandboxStatus::Paused,
        MINUTE,
        |next| {
            next.runtime = None;
            next.credential.current = None;
            next.credential.delivered = false;
            next.lifecycle.home_recovery = None;
            next.lifecycle.checkpoints.latest = Some(
                SandboxCheckpointRef::seal(
                    &layer3_adapter::CheckpointReceipt {
                        epoch: 1,
                        object_reference: "fixture/usage-checkpoint".into(),
                        sha256: "b".repeat(64),
                        writers: layer3_adapter::WriterState::Held,
                    },
                    &[],
                    MINUTE,
                )
                .unwrap(),
            );
        },
    )
    .await;
    checkpoint(&fixture, &parent, TWO_MINUTES).await;
    let paused = assert_chain(&fixture, &parent).await;
    let paused_minute = paused
        .iter()
        .find(|event| {
            event.started_at == timestamp(MINUTE).unwrap()
                && event.ended_at == timestamp(TWO_MINUTES).unwrap()
        })
        .unwrap();
    assert_eq!(paused_minute.quantity, quantities(0, 60));
    assert_eq!(paused_minute.allocation.cpu_millis, 0);
    assert_eq!(paused_minute.allocation.memory_mib, 0);

    transition(
        &fixture,
        &mut parent,
        SandboxStatus::Reviving,
        TWO_MINUTES,
        |_| {},
    )
    .await;
    transition(
        &fixture,
        &mut parent,
        SandboxStatus::Active,
        TWO_MINUTES,
        |next| {
            next.lifecycle.home_recovery = None;
            next.runtime = Some(RuntimeBinding {
                bound_at: TWO_MINUTES.into(),
                ..runtime
            });
        },
    )
    .await;
    let before_retire = assert_chain(&fixture, &parent).await;
    assert!(before_retire
        .iter()
        .any(|event| event.kind == UsageEventKind::Resumed));

    let store = fixture
        .store
        .clone()
        .enable_agent_ownership("fixture-billing-retirement".into())
        .await
        .unwrap();
    let request = retirement(&parent);
    let RetirementOutcome::Sealed(receipt) =
        constructed(|| store.seal_retirement_with_wake(&request, |_, _| {}))
            .await
            .unwrap()
    else {
        panic!("expected fresh retirement");
    };
    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert_eq!(
        constructed(|| store.publish_retirement(&target, request.now_ms, Duration::ZERO))
            .await
            .unwrap(),
        RetirementPublication::Pending,
    );

    settle_home(&store, &parent, disk_seconds).await;
    let publication_time = request.now_ms + 20_000;
    let final_publication =
        constructed(|| store.publish_retirement(&target, publication_time, Duration::ZERO))
            .await
            .unwrap();
    assert!(matches!(
        final_publication,
        RetirementPublication::Retired { .. }
    ));
    let retired = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    let ledger = assert_chain(&fixture, &retired).await;
    let usage = store.usage(&parent.id).await.unwrap().unwrap();
    assert_eq!(usage.totals, quantities(85, 120 + disk_seconds));
    assert_eq!(usage.allocation, Default::default());
    assert!(usage.complete_lifecycle);
    project(&fixture, &retired, &ledger).await;
    let frozen = events(&fixture, parent.id.as_str()).await;
    let wire = allocated_events(&fixture, &parent).await;
    let facts = &wire[1..];
    assert_eq!(wire_quantities(facts, NOW), quantities(60, 60));
    assert_eq!(wire_quantities(facts, MINUTE), quantities(0, 60));
    let tail = wire_quantities(facts, TWO_MINUTES);
    assert_eq!(tail, quantities(25, disk_seconds));
    assert_eq!(
        (tail.cpu_millis_seconds + tail.memory_mib_seconds) / 100 + tail.disk_gib_seconds * 5,
        milli_credits
    );
    let statements =
        continuity::allocated_statements(&fixture.capture(), &frozen[0].stream_id).await;
    assert_eq!(statements.len(), 3);
    assert_eq!(
        statements[2].0.end_boundary,
        crate::sandbox_usage_export::completeness_contract::Boundary::Retirement
    );
    assert!(statements.iter().all(
        |(statement, _)| statement.capture_revision.0 == usage.revision
            && statement.capture_revision == statement.projected_revision
    ));

    for published_at in [publication_time, publication_time + 60_000] {
        assert_eq!(
            constructed(|| store.publish_retirement(&target, published_at, Duration::ZERO))
                .await
                .unwrap(),
            final_publication,
        );
    }
    checkpoint(&fixture, &retired, STOP).await;
    assert_eq!(store.usage(&parent.id).await.unwrap(), Some(usage));
    assert_eq!(assert_chain(&fixture, &retired).await, ledger);
    for row in &ledger {
        assert!(!fixture
            .capture()
            .project_one(&source_id(&retired, row.revision), now())
            .await
            .unwrap());
    }
    let after_replay = events(&fixture, parent.id.as_str()).await;
    assert_eq!(after_replay.len(), frozen.len());
    assert!(after_replay
        .iter()
        .zip(&frozen)
        .all(|(after, before)| after.payload == before.payload && after.digest == before.digest));
    continuity::write_allocated_fixture(case, &frozen, &statements);
    fixture.db.drop().await.unwrap();
}

fn retirement(parent: &Sandbox) -> RetireRequest<'_> {
    RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-billing-retirement",
        member: "fixture-billing-retirement",
        now_ms: i64::try_from(timestamp(STOP).unwrap() * 1000).unwrap(),
    }
}

async fn settle_home(store: &MongoSandboxStore, parent: &Sandbox, disk_seconds: u64) {
    let original = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_deref()
        .unwrap();
    let stop_ms = retirement(parent).now_ms;
    let outbox = store.outbox_debts();
    let bucket = layer2_core::sandbox_shard_id(parent.id.as_str());
    let now_ms = outbox.server_time_ms().await.unwrap();
    let pending = outbox.due_in(&[bucket], now_ms, 20).await.unwrap();
    let debt = pending
        .iter()
        .find(|debt| matches!(debt.payload, DebtPayload::Home(_)))
        .unwrap();
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(debt, "fixture-home-worker", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("expected original Home debt");
    };
    if disk_seconds > 25 {
        let disk_stop_ms = stop_ms + i64::try_from(disk_seconds - 25).unwrap() * 1000;
        assert!(outbox
            .retain_retirement_usage_observation(&claim, original, disk_stop_ms, false, true)
            .await
            .unwrap());
    }
    assert!(outbox
        .retain_retirement_usage_observation(&claim, original, stop_ms, true, true)
        .await
        .unwrap());
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-home-finality".into()
                },
                stop_ms + 20_000
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(layer2_core::OutboxStatus::Settled),
    );
    assert!(!outbox
        .retain_retirement_usage_observation(&claim, original, stop_ms + 35_000, true, true)
        .await
        .unwrap());
}

async fn transition(
    fixture: &Fixture,
    current: &mut Sandbox,
    status: SandboxStatus,
    at: &str,
    change: impl FnOnce(&mut Sandbox),
) {
    let mut next = current.clone();
    change(&mut next);
    if matches!(status, SandboxStatus::Pausing | SandboxStatus::Reviving) {
        let kind = if status == SandboxStatus::Pausing {
            MajorOpKind::PauseSandbox
        } else {
            MajorOpKind::ReviveSandbox
        };
        let lease = ActiveOpLease::successor(
            current.operation_lease(),
            format!("fixture-{}", status.as_str()),
            kind,
            "fixture-billing-retirement".into(),
            i64::try_from(timestamp(at).unwrap() * 1_000).unwrap(),
        )
        .unwrap();
        if status == SandboxStatus::Pausing {
            next.begin_pause(at.into(), None, lease).unwrap();
        } else {
            next.begin_revive(at.into(), lease).unwrap();
        }
    } else {
        next.transition(status, at.into(), None).unwrap();
    }
    constructed(|| {
        fixture
            .store
            .commit(SandboxTransaction::SaveSandboxAndAppend {
                expected_revision: current.revision,
                event_at: at.into(),
                event: SandboxEventKind::StatusChanged {
                    from: current.status,
                    to: status,
                },
                sandbox: Box::new(next.clone()),
                command_revival: None,
                released_runtime: None,
            })
    })
    .await
    .unwrap();
    *current = fixture.store.get_sandbox(&next.id).await.unwrap().unwrap();
    assert_eq!(current.revision, next.revision);
    assert_chain(fixture, current).await;
}

async fn checkpoint(fixture: &Fixture, parent: &Sandbox, at: &str) {
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), at)
        .await
        .unwrap();
}
