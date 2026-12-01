use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{AgentLogStore, AgentStore};
use layer2_core::sandbox::{AgentLogKind, AgentStatus, SandboxCheckpointRef};
use layer3_adapter::{CheckpointReceipt, WriterState};
use mongodb::bson::DateTime;

pub(super) async fn retirement_across_restart_preserves_history_without_snapshot_cleanup(
    database: mongodb::Database,
    store: MongoSandboxStore,
) {
    let member = store
        .seed_native_retirement_fixture("sbx_retained_checkpoint")
        .await;
    let mut parent = store
        .get_sandbox(&member.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let checkpoint = SandboxCheckpointRef::seal(
        &CheckpointReceipt {
            epoch: 1,
            object_reference: "fixture/retirement-checkpoint".into(),
            sha256: "d".repeat(64),
            writers: WriterState::Resumed,
        },
        &[],
        parent.created_at.clone(),
    )
    .unwrap();
    parent.lifecycle.checkpoints.publish(checkpoint).unwrap();
    parent.revision += 1;
    store
        .save_sandbox(parent.revision - 1, parent.clone())
        .await
        .unwrap();

    // This Sandbox's runtime binding names a synthetic, unreachable runtime.
    let now = SystemTime::now();
    let mut agent = lifecycle_queue_tests::ready_agent(&parent, now);
    agent.conversation.runtime_generation = member.runtime.provision_generation;
    store.create_agent(agent.clone()).await.unwrap();
    let entry = store
        .append_agent_log(
            &agent.id,
            rfc3339_at(now),
            AgentLogKind::OwnerMessage {
                content: "retained owner history".into(),
            },
        )
        .await
        .unwrap();
    let seal_at = DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-retained-checkpoint",
        member: "fixture-first-manager",
        now_ms: seal_at,
    };
    let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap() else {
        panic!("expected a fresh retirement seal");
    };
    let pending = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(pending.status, SandboxStatus::Retiring);
    assert_eq!(pending.runtime, parent.runtime);
    assert_eq!(pending.lifecycle.checkpoints, parent.lifecycle.checkpoints);
    assert!(pending.purge_after.is_none());
    let closed = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(closed.status, AgentStatus::Deleted);
    assert_eq!(
        closed.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    let history = store.agent_log(&agent.id, 0, 100).await.unwrap();
    assert_eq!(history.first(), Some(&entry));
    assert!(matches!(
        history.last().unwrap().kind,
        AgentLogKind::Deleted
    ));
    assert!(store.sandbox_events(&parent.id, 0, 100).await.unwrap().iter().any(|event| {
        matches!(&event.kind, SandboxEventKind::AgentDeleted { agent_id } if agent_id == &agent.id)
    }));

    let restarted = MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let retention = Duration::from_secs(3_600);
    assert_eq!(
        restarted
            .publish_retirement(&target, seal_at, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(
        restarted.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(receipt.clone())
    );

    let now_ms = DateTime::now().timestamp_millis();
    restarted
        .settle_fixture_retirement_home(&parent.id, now_ms)
        .await;
    let published = restarted
        .publish_retirement(&target, now_ms, retention)
        .await
        .unwrap();
    let expected = crate::sandbox::native_retire::retirement_time(now_ms, retention).unwrap();
    assert_eq!(
        published,
        RetirementPublication::Retired {
            purge_after: expected.clone()
        }
    );
    assert_eq!(
        restarted.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Retired {
            receipt,
            purge_after: expected.clone()
        }
    );
    let retired = restarted.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(!restarted
        .check_retirement_removal(
            &target,
            Some(&crate::sandbox::native_retire::retirement_time(now_ms, Duration::ZERO).unwrap())
        )
        .await
        .unwrap());
    assert!(restarted
        .check_retirement_removal(&target, Some(&expected))
        .await
        .unwrap());
    assert_eq!(retired.purge_after, Some(expected));
    assert!(retired.runtime.is_none());
    assert_eq!(retired.lifecycle.checkpoints, parent.lifecycle.checkpoints);
    assert_eq!(restarted.get_agent(&agent.id).await.unwrap(), Some(closed));
    assert_eq!(
        restarted.agent_log(&agent.id, 0, 100).await.unwrap(),
        history
    );
    database.drop().await.unwrap();
}

#[tokio::test]
async fn unavailable_runtime_observations_preserve_historical_retirement_authority() {
    use crate::sandbox::reconciliation::SandboxReconciler;

    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    let active = harness.drive_active(&created.id, now).await;
    let retirement_at = SystemTime::now();
    let agent = lifecycle_queue_tests::ready_agent(&active, retirement_at);
    harness.store.create_agent(agent.clone()).await.unwrap();
    let mut retiring = active.clone();
    retiring
        .begin_retirement(rfc3339_at(retirement_at))
        .unwrap();
    harness
        .store
        .save_sandbox(active.revision, retiring.clone())
        .await
        .unwrap();

    // An empty stale scan followed by the actual runtime must preserve authority.
    let stale = Arc::new(CodexAdapter::with_backend(
        super::reconciliation_tests::InventoryProbe::new(
            harness.backend.clone(),
            vec![Ok(Vec::new())],
        ),
        CodexSandboxSpec::default(),
    ));
    SandboxReconciler::new(
        harness.store.clone(),
        stale,
        Arc::new(harness.policy.clone()),
        "test".into(),
    )
    .initialize(retirement_at)
    .await
    .unwrap();
    assert_eq!(harness.stored(&active.id).await, retiring);
    assert_eq!(
        harness.store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );

    let runtime = RuntimeHandle(retiring.runtime.as_ref().unwrap().runtime_id.clone());
    harness.adapter.teardown(&runtime).await.unwrap();
    // The startup inventory itself is global evidence: its failure still stops startup.
    let global = Arc::new(CodexAdapter::with_backend(
        super::reconciliation_tests::InventoryProbe::new(
            harness.backend.clone(),
            vec![Err(layer3_adapter::AdapterError::Unavailable(
                "inventory unavailable".into(),
            ))],
        ),
        CodexSandboxSpec::default(),
    ));
    assert!(SandboxReconciler::new(
        harness.store.clone(),
        global,
        Arc::new(harness.policy.clone()),
        "test".into()
    )
    .initialize(retirement_at)
    .await
    .is_err());
    assert_eq!(harness.stored(&active.id).await, retiring);
    // A per-Sandbox final loss observation that is unavailable defers only this
    // binding (#3187). Without fresh absence evidence nothing is settled.
    let unavailable = Arc::new(CodexAdapter::with_backend(
        super::reconciliation_tests::InventoryProbe::new(
            harness.backend.clone(),
            vec![
                Ok(Vec::new()),
                Err(layer3_adapter::AdapterError::Unavailable(
                    "inventory unavailable".into(),
                )),
            ],
        ),
        CodexSandboxSpec::default(),
    ));
    SandboxReconciler::new(
        harness.store.clone(),
        unavailable,
        Arc::new(harness.policy.clone()),
        "test".into(),
    )
    .initialize(retirement_at)
    .await
    .unwrap();
    assert_eq!(harness.stored(&active.id).await, retiring);
    assert_eq!(
        harness.store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
}

pub(super) async fn settle_single_retirement_home(
    store: &crate::store::MongoSandboxStore,
    sandbox_id: &SandboxId,
    now_ms: i64,
) {
    use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition};
    use layer2_core::{sandbox_shard_id, OutboxStatus};

    let writer = store.outbox_debts();
    let mut candidates = writer
        .due_in(&[sandbox_shard_id(sandbox_id.as_str())], now_ms, 10)
        .await
        .unwrap();
    candidates.retain(|debt| {
        debt.sandbox_id == sandbox_id.as_str()
            && debt.kind == layer2_core::CompensationDebtKind::HomeStorageRelease
    });
    let [home] = candidates.as_slice() else {
        panic!("expected the Sandbox's original home debt");
    };
    let DebtPayload::Home(target) = &home.payload else {
        panic!("expected the original confirmed home");
    };
    assert_eq!(target.home.sandbox_id, sandbox_id.as_str());
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(home, "fixture-retirement-worker", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("expected the home debt claim");
    };
    assert_eq!(
        writer
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-original-home-absence".into(),
                },
                now_ms,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
}

impl crate::store::MongoSandboxStore {
    pub(crate) async fn settle_fixture_retirement_home(&self, sandbox_id: &SandboxId, now_ms: i64) {
        settle_single_retirement_home(self, sandbox_id, now_ms).await;
    }
}
