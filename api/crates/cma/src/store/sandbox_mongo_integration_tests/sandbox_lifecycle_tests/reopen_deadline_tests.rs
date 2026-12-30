use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn issue_1164_mongo_reopen_deadline_reads_first_failure_after_phase_progress() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("reopen_deadline_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let sandbox = SandboxId("sbx_reopen_deadline_fixture".into());
    let failure = || {
        SandboxEventKind::Historical(serde_json::json!({
            "type": "work_step_failed",
            "step": {"kind": "run_lifecycle_operation"},
            "failure": {"class": "retryable_transient", "detail": "synthetic retry"},
        }))
    };
    let events = [
        ("00", failure()),
        (
            "01",
            SandboxEventKind::Historical(serde_json::json!({
                "type": "work_step_completed",
                "step": {"kind": "run_lifecycle_operation"},
            })),
        ),
        ("02", failure()),
        ("03", failure()),
    ];
    let documents = events
        .into_iter()
        .enumerate()
        .map(|(index, (second, kind))| {
            event_document(&SandboxEvent {
                sandbox_id: sandbox.clone(),
                seq: index as u64 + 1,
                appended_at: format!("2026-01-01T00:00:{second}Z"),
                kind,
            })
            .unwrap()
        })
        .collect::<Vec<_>>();
    store.sandbox_events.insert_many(documents).await.unwrap();
    assert_eq!(
        store
            .lifecycle_retry_started_at(&sandbox, "2026-01-01T00:00:00Z")
            .await
            .unwrap()
            .as_deref(),
        Some("2026-01-01T00:00:02Z"),
    );
    client.database(&name).drop().await.unwrap();
}

pub(in crate::store::sandbox_mongo_integration_tests) async fn lose_commit_acknowledgement(
    admin: &mongodb::Database,
    app_name: &str,
) -> i64 {
    let response = admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 5_i32},
            "data": {
                "failCommands": ["commitTransaction"],
                "appName": app_name,
                "writeConcernError": {
                    "code": 50_i32,
                    "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected ambiguous lifecycle commit",
                },
            },
        })
        .await
        .unwrap();
    failpoint_entries(&response)
}

pub(in crate::store::sandbox_mongo_integration_tests) async fn disable_commit_failpoint(
    admin: &mongodb::Database,
) -> i64 {
    let response = admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .expect("commit failpoint must be disabled before assertions");
    failpoint_entries(&response)
}

fn failpoint_entries(response: &mongodb::bson::Document) -> i64 {
    response
        .get_i64("count")
        .or_else(|_| response.get_i32("count").map(i64::from))
        .expect("MongoDB must report failpoint entries")
}

use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
};

pub(super) async fn debt_inventory(
    debts: &mongodb::Collection<Document>,
    ctx: &OperationContext,
) -> Vec<Document> {
    use futures_util::TryStreamExt;
    debts
        .find(doc! {
            "sandbox_id": ctx.resource_id(),
            "op_id": &ctx.lease.op_id,
            "op_fence": i64::try_from(ctx.lease.originating_fence()).unwrap(),
        })
        .sort(doc! {"_id": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

pub(super) fn assert_create_rollback_debts(
    rows: &[Document],
    ctx: &OperationContext,
    parent: &Sandbox,
    settled: bool,
) {
    use layer2_core::CompensationDebtKind;
    let keys = ctx.keys();
    assert_eq!(rows.len(), if settled { 2 } else { 1 });
    let guard_key = keys.compensation_debt_key(CompensationDebtKind::CredentialRevoke);
    let guard = rows
        .iter()
        .find(|row| row.get_str("_id").unwrap() == guard_key)
        .unwrap();
    assert_eq!(
        guard.get_str("status").unwrap(),
        if settled { "settled" } else { "guard_pending" }
    );
    assert_eq!(
        guard.get_document("payload").unwrap(),
        &doc! {"mint_op_id": keys.credential_issuance_key().as_str()}
    );
    assert!(!guard.contains_key("prepared"));
    if settled {
        assert_eq!(
            guard.get_document("guard_resolution").unwrap(),
            &doc! {"kind": "dispatch_never_reserved", "retirement": null}
        );
        let home_key = keys.compensation_debt_key(CompensationDebtKind::HomeStorageRelease);
        let debt = rows
            .iter()
            .find(|row| row.get_str("_id").unwrap() == home_key)
            .unwrap();
        let home = parent.lifecycle.home.as_ref().unwrap();
        let receipt = home.receipt.as_ref().unwrap();
        let expected = crate::store::outbox_debts::HomeTarget {
            allocation_id: receipt.storage_reference.clone(),
            allocation_uid: receipt.storage_generation.clone(),
            home: home.request.clone(),
            receipt: Some(receipt.clone()),
        };
        assert_eq!(debt.get_str("status").unwrap(), "pending");
        assert_eq!(
            debt.get_document("payload").unwrap(),
            &mongodb::bson::serialize_to_document(&expected).unwrap()
        );
    } else {
        assert!(!guard.contains_key("guard_resolution"));
    }
}

pub(super) async fn cancel_pause_after_takeover(uri: &str) {
    for saved_permit in [false, true] {
        cancel_pause_after_takeover_case(uri, saved_permit).await;
    }
}

async fn cancel_pause_after_takeover_case(uri: &str, saved_permit: bool) {
    use super::failed_result_tests::terminal_event_tests::{
        expire_fixture_custody, quiescence_proof,
    };
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let app_name = format!("cma-cancel-event-{suffix}");
    let name = format!("cma_cancel_{suffix}");
    let admin = Client::with_uri_str(uri).await.unwrap().database("admin");
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(app_name.clone());
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (active, agents) = active_pause_fixture(&store, "cancel").await;
    let mut tx = client.start_session().await.unwrap();
    let (tx, pausing, _) = stage_pause(&store, &mut tx, &active, "cancel-pause", NOW)
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(tx).await,
        CommitOutcome::Committed
    ));
    let shard = layer2_core::sandbox_shard_id(active.id.as_str());
    let mut stale = store
        .read_admitted_sandbox_operation(&active.id, shard)
        .await
        .unwrap()
        .unwrap();
    let binding = pausing.runtime.as_ref().unwrap();
    let native = pausing
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_ref()
        .unwrap();
    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle(binding.runtime_id.clone()),
        generation: binding.provision_generation.unwrap(),
        controller_uid: native.sandbox_uid.clone(),
        resource_version: "before-suspend".into(),
        operation_id: stale
            .keys()
            .supervisor_operation_key("pause.suspend")
            .to_string(),
        action: RuntimeTransitionAction::Suspend,
    };
    if saved_permit {
        assert_eq!(
            store
                .retained_transition_permit(&stale, &pausing, Some(&permit))
                .await
                .unwrap(),
            Confirmed::Applied(Some(permit.clone()))
        );
    }
    let phases = store.sandbox_phases("pausing");
    let cause = RollbackCause::EffectRefused;
    assert_eq!(
        phases
            .mark_fencing_rollback(&stale, Some(cause))
            .await
            .unwrap(),
        Confirmed::Applied(cause)
    );
    stale.lease.phase = OpExecPhase::FencingRollback;
    expire_fixture_custody(&store, &stale).await;
    let expired = store
        .read_admitted_sandbox_operation(&active.id, shard)
        .await
        .unwrap()
        .unwrap();
    let Confirmed::Applied(ctx) = phases
        .claim_expired_operation(&expired, "fixture-successor", expired.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("expected Pause rollback takeover");
    };
    let parent_before = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(parent_before.operation_lease(), Some(&ctx.lease));
    assert_eq!(ctx.lease.deadline_at_ms, stale.lease.deadline_at_ms);
    assert_eq!(
        ctx.lease.originating_fence(),
        stale.lease.originating_fence()
    );
    assert_eq!(ctx.quiescence_target, stale.quiescence_target);
    // Rollback may close the old dispatch, but may never reserve another one.
    assert_eq!(
        store
            .retained_transition_permit(&ctx, &parent_before, Some(&permit))
            .await
            .unwrap(),
        Confirmed::Superseded
    );
    assert_eq!(
        store
            .retained_transition_permit(&ctx, &parent_before, None)
            .await
            .unwrap(),
        Confirmed::Replayed(saved_permit.then(|| permit.clone()))
    );
    let mut children = Vec::new();
    for agent in &agents {
        let parked = store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(parked.status, AgentStatus::Paused);
        children.push((parked, store.agent_log(&agent.id, 0, 200).await.unwrap()));
    }
    let events_before = store.sandbox_events(&active.id, 0, 200).await.unwrap();
    let at = layer2_core::now_rfc3339();
    let foreign_event = SandboxEvent {
        sandbox_id: active.id.clone(),
        seq: events_before.last().unwrap().seq + 1,
        appended_at: at.clone(),
        kind: SandboxEventKind::Created,
    };
    let raw_event = event_document(&foreign_event).unwrap();
    let filter = doc! {"_id": raw_event.get_str("_id").unwrap()};
    let publish = |store: &MongoSandboxStore, ctx: &OperationContext| {
        let store = store.clone();
        let ctx = ctx.clone();
        let at = at.clone();
        async move {
            store
                .publish_retained_pause_cancellation(
                    &ctx,
                    quiescence_proof(&ctx),
                    cause,
                    &at,
                    |current| {
                        let mut next = current.clone();
                        next.lifecycle.home_recovery = None;
                        next.lifecycle.paused_notice = None;
                        next.transition(SandboxStatus::Active, at.clone(), None)
                            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                        next.validate()
                            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                        Ok(next)
                    },
                )
                .await
        }
    };
    assert_eq!(
        publish(&store, &stale).await.unwrap(),
        Confirmed::StaleFence
    );
    store.sandbox_events.insert_one(&raw_event).await.unwrap();
    assert_eq!(
        publish(&store, &ctx).await,
        Err(SandboxStoreError::SequenceConflict)
    );
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(parent_before.clone())
    );
    assert_eq!(
        store.sandbox_events(&active.id, 0, 200).await.unwrap(),
        events_before
    );
    for (parked, logs) in &children {
        assert_eq!(
            store.get_agent(&parked.id).await.unwrap().as_ref(),
            Some(parked)
        );
        assert_eq!(store.agent_log(&parked.id, 0, 200).await.unwrap(), *logs);
    }
    assert_eq!(
        store.sandbox_events.find_one(filter.clone()).await.unwrap(),
        Some(raw_event)
    );
    assert_eq!(
        store
            .sandbox_events
            .delete_one(filter)
            .await
            .unwrap()
            .deleted_count,
        1
    );
    let before = lose_commit_acknowledgement(&admin, &app_name).await;
    let result = publish(&store, &ctx).await;
    assert!(disable_commit_failpoint(&admin).await > before);
    assert_eq!(result.unwrap(), Confirmed::Replayed(()));
    let fresh = MongoSandboxStore::open(&client, &name).await.unwrap();
    let restored = fresh.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(restored.status, SandboxStatus::Active);
    assert_eq!(restored.revision, parent_before.revision + 1);
    assert_eq!(restored.runtime, active.runtime);
    assert_eq!(restored.lifecycle.home, active.lifecycle.home);
    assert_eq!(restored.operation_lease(), Some(&ctx.lease));
    assert_eq!(pausing.runtime, restored.runtime);
    let events = fresh.sandbox_events(&active.id, 0, 200).await.unwrap();
    assert!(events.starts_with(&events_before));
    assert_eq!(events.len(), events_before.len() + children.len() + 1);
    assert_eq!(
        events[events_before.len()].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Pausing,
            to: SandboxStatus::Active,
        }
    );
    for (parked, logs) in children {
        let ready = fresh.get_agent(&parked.id).await.unwrap().unwrap();
        assert_eq!(ready.status, AgentStatus::Ready);
        assert_eq!(
            ready.conversation.conversation_id,
            parked.conversation.conversation_id
        );
        assert_eq!(
            ready.conversation.runtime_generation,
            parked.conversation.runtime_generation
        );
        assert_eq!(
            ready.conversation.last_seq,
            parked.conversation.last_seq + 1
        );
        let history = fresh.agent_log(&parked.id, 0, 200).await.unwrap();
        assert!(history.starts_with(&logs));
        assert_eq!(history.len(), logs.len() + 1);
        assert_eq!(
            history.last().unwrap().kind,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Paused,
                to: AgentStatus::Ready
            }
        );
        assert_eq!(
            events
                .iter()
                .skip(events_before.len())
                .filter(|event| event.kind
                    == SandboxEventKind::AgentStatusChanged {
                        agent_id: parked.id.clone(),
                        from: AgentStatus::Paused,
                        to: AgentStatus::Ready,
                    })
                .count(),
            1
        );
        assert_eq!(
            publish(&fresh, &ctx).await.unwrap(),
            Confirmed::Replayed(())
        );
        assert_eq!(fresh.agent_log(&parked.id, 0, 200).await.unwrap(), history);
        assert_eq!(fresh.get_agent(&parked.id).await.unwrap(), Some(ready));
    }
    assert_eq!(
        fresh.sandbox_events(&active.id, 0, 200).await.unwrap(),
        events
    );
    assert_eq!(fresh.get_sandbox(&active.id).await.unwrap(), Some(restored));
    client.database(&name).drop().await.unwrap();
}
