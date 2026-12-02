use super::retirement::finality_loss;
use super::*;
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition};
use layer2_core::{sandbox_shard_id, OutboxStatus};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_finality_reconciles_commit_uncertainty_without_duplicate_history() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    for segmented in [false, true] {
        for mode in ["committed", "uncommitted", "transient", "abort"] {
            let suffix = uuid::Uuid::new_v4().simple().to_string();
            let name = format!("retirement_commit_{suffix}");
            let app_name = format!("retirement-{suffix}");
            let mut options = ClientOptions::parse(&uri).await.unwrap();
            options.app_name = Some(app_name.clone());
            let client = Client::with_options(options).unwrap();
            let store = MongoSandboxStore::open(&client, &name).await.unwrap();
            let (sandbox, children) = retirement::retiring(&store, segmented).await;
            let child = &children[0];
            let history = store.agent_log(&child.id, 0, 100).await.unwrap();
            let (times, data) = match mode {
                "committed" => (
                    5_i32,
                    doc! {"failCommands":["commitTransaction"], "appName":&app_name,
                    "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"injected retirement commit uncertainty"}},
                ),
                "uncommitted" => (
                    5_i32,
                    doc! {"failCommands":["commitTransaction"], "appName":&app_name,
                    "errorCode":50_i32,"errorLabels":["UnknownTransactionCommitResult"]},
                ),
                "transient" => (
                    1_i32,
                    doc! {"failCommands":["update"], "appName":&app_name,
                    "errorCode":112_i32,"errorLabels":["TransientTransactionError"]},
                ),
                "abort" => (
                    1_i32,
                    doc! {"failCommands":["insert"], "appName":&app_name,"errorCode":2_i32},
                ),
                _ => unreachable!(),
            };
            admin
                .database("admin")
                .run_command(
                    doc! {"configureFailPoint":"failCommand", "mode":{"times":times},"data":data},
                )
                .await
                .unwrap();
            let outcome = store.recover_runtime_loss(finality_loss(&sandbox)).await;
            disable_failpoint(&admin).await;
            if matches!(mode, "uncommitted" | "abort") {
                assert!(
                    matches!(outcome, Err(SandboxStoreError::Unavailable(_))),
                    "{mode}: {outcome:?}"
                );
                assert_eq!(
                    store.get_sandbox(&sandbox.id).await.unwrap(),
                    Some(sandbox.clone())
                );
                for child in &children {
                    assert_eq!(
                        store.get_agent(&child.id).await.unwrap(),
                        Some(child.clone())
                    );
                }
                assert_eq!(store.agent_log(&child.id, 0, 100).await.unwrap(), history);
                assert_eq!(
                    store
                        .recover_runtime_loss(finality_loss(&sandbox))
                        .await
                        .unwrap(),
                    SandboxRuntimeLossOutcome::RecoveryScheduled
                );
            } else {
                assert_eq!(
                    outcome.unwrap(),
                    SandboxRuntimeLossOutcome::RecoveryScheduled
                );
            }
            let stop = child.operation_lease().unwrap();
            let settled = store.get_agent(&child.id).await.unwrap().unwrap();
            assert_eq!(
                settled.status,
                AgentStatus::Stopped,
                "segmented={segmented}, {mode}"
            );
            assert_eq!(settled.stop_reason, Some(AgentStopReason::Owner));
            assert!(settled.operation_lease().is_none());
            assert!(settled.work.is_settled());
            assert_eq!(settled.operation_fence(), stop.op_fence);
            let row = store
                .agents
                .find_one(doc! {"_id": child.id.as_str()})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                row.get("op_lease"),
                Some(&mongodb::bson::serialize_to_bson(stop).unwrap())
            );
            assert_eq!(
                row.get_document("agent_settled_operation").unwrap(),
                &doc! {
                    "operation_id": &stop.op_id,
                    "op_fence": i64::try_from(stop.op_fence).unwrap(),
                    "observation_generation": i64::try_from(settled.revision).unwrap(),
                }
            );
            let logs = store.agent_log(&child.id, 0, 100).await.unwrap();
            assert_eq!(&logs[..history.len()], history);
            assert_eq!(
                logs.iter()
                    .filter(|l| l.kind == AgentLogKind::TurnInterrupted { turn_sequence: 5 })
                    .count(),
                1
            );
            let restarted = MongoSandboxStore::open(&client, &name).await.unwrap();
            assert_eq!(restarted.get_agent(&child.id).await.unwrap(), Some(settled));
            assert_eq!(
                restarted
                    .recover_runtime_loss(finality_loss(&sandbox))
                    .await
                    .unwrap(),
                SandboxRuntimeLossOutcome::Superseded
            );
            assert_eq!(restarted.agent_log(&child.id, 0, 100).await.unwrap(), logs);
            client.database(&name).drop().await.unwrap();
        }
        assert_retirement_stop_receipt_refusals(segmented).await;
    }
}

async fn assert_retirement_stop_receipt_refusals(segmented: bool) {
    let (client, name, store) = database().await;
    let (sandbox, children) = retirement::retiring(&store, segmented).await;
    let child = &children[0];
    let stop = child.operation_lease().unwrap();
    let id = doc! {"_id": child.id.as_str()};
    let original = store.agents.find_one(id.clone()).await.unwrap().unwrap();
    let history = store.agent_log(&child.id, 0, 100).await.unwrap();
    let request = finality_loss(&sandbox);
    let fence = i64::try_from(stop.op_fence).unwrap();
    for invalid in [
        doc! {"$unset": {"op_lease": ""}},
        doc! {"$set": {"op_lease": {"op_fence": fence}}},
        doc! {"$set": {"agent_settled_operation": {
            "operation_id": &stop.op_id, "op_fence": fence,
            "observation_generation": i64::try_from(child.revision).unwrap(),
        }}},
        doc! {"$set": {"op_lease.op_id": ""}},
        doc! {"$set": {"op_lease.owner_member": ""}},
        doc! {"$set": {"op_lease.op_kind": "restart_agent"}},
        doc! {"$set": {"op_lease.admitted_fence": 0_i64}},
        doc! {"$set": {"op_lease.admitted_fence": fence + 1}},
    ] {
        store
            .agents
            .update_one(id.clone(), invalid.clone())
            .await
            .unwrap();
        let before = store.agents.find_one(id.clone()).await.unwrap().unwrap();
        let outcome = store.recover_runtime_loss(request.clone()).await;
        assert!(
            matches!(
                outcome,
                Err(SandboxStoreError::Conflict | SandboxStoreError::Corrupt(_))
                    | Ok(SandboxRuntimeLossOutcome::NotEligible)
            ),
            "segmented={segmented}, invalid custody {invalid:?}: {outcome:?}"
        );
        assert_eq!(
            store.get_sandbox(&sandbox.id).await.unwrap(),
            Some(sandbox.clone())
        );
        assert_eq!(
            store.agents.find_one(id.clone()).await.unwrap(),
            Some(before)
        );
        for sibling in &children[1..] {
            assert_eq!(
                store.get_agent(&sibling.id).await.unwrap(),
                Some(sibling.clone())
            );
        }
        assert_eq!(store.agent_log(&child.id, 0, 100).await.unwrap(), history);
        store
            .agents
            .replace_one(id.clone(), original.clone())
            .await
            .unwrap();
    }

    let mut session = client.start_session().await.unwrap();
    let RecoveryApplication::Persist(receipt) = apply_attempt(&store, &request, None, &mut session)
        .await
        .unwrap()
    else {
        panic!("expected retirement publication")
    };
    assert_eq!(receipt.retired_stops.len(), 1);
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    let committed_time = session.operation_time().unwrap();
    assert!(reconciliation::reconcile(&store, &receipt, committed_time)
        .await
        .unwrap());
    let settled = store.agents.find_one(id.clone()).await.unwrap().unwrap();
    let decoded = store.get_agent(&child.id).await.unwrap();
    for invalid in [
        doc! {"$unset": {"agent_settled_operation": ""},
        "$set": {"op_lease": {"op_fence": fence}}},
        doc! {"$inc": {"agent_settled_operation.observation_generation": 1_i64}},
        doc! {"$set": {"op_lease.owner_member": "other-member"}},
    ] {
        store
            .agents
            .update_one(id.clone(), invalid.clone())
            .session(&mut session)
            .await
            .unwrap();
        let changed_time = session.operation_time().unwrap();
        assert_eq!(store.get_agent(&child.id).await.unwrap(), decoded);
        assert!(
            !reconciliation::reconcile(&store, &receipt, changed_time)
                .await
                .unwrap(),
            "segmented={segmented}, invalid settlement {invalid:?}"
        );
        assert!(reconciliation::reconcile(&store, &receipt, committed_time)
            .await
            .unwrap());
        store
            .agents
            .replace_one(id.clone(), settled.clone())
            .await
            .unwrap();
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_finality_child_write_invalidates_transaction_snapshot() {
    for segmented in [false, true] {
        let (client, name, store) = database().await;
        let (sandbox, children) = retirement::retiring(&store, segmented).await;
        let mut session = client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        scope
            .find_one(&store.sandboxes, doc! {"_id":sandbox.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let mut child = children[1].clone();
        child.revision += 1;
        child
            .work
            .cleanup_debt
            .push(layer2_core::sandbox::AgentCleanupDebt {
                effect: AgentEffect::CloseProcess,
                operation_id: "concurrent-external".into(),
                request_sha256: "c".repeat(64),
            });
        store
            .save_agent(children[1].revision, child.clone())
            .await
            .unwrap();
        let attempted =
            transaction::apply_scoped(&store, &finality_loss(&sandbox), None, scope).await;
        assert!(matches!(attempted, Err(ApplyError::Driver(error)) if is_transient(&error)));
        session.abort_transaction().await.unwrap();
        assert_eq!(
            store
                .recover_runtime_loss(finality_loss(&sandbox))
                .await
                .unwrap(),
            SandboxRuntimeLossOutcome::NotEligible
        );
        assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
        assert_eq!(store.get_agent(&child.id).await.unwrap(), Some(child));
        client.database(&name).drop().await.unwrap();
    }
}

pub(super) async fn settle_original_home(store: &MongoSandboxStore, parent: &Sandbox, at: i64) {
    let writer = store.outbox_debts();
    let due = writer
        .due_in(&[sandbox_shard_id(parent.id.as_str())], at, 10)
        .await
        .unwrap();
    let [candidate] = due.as_slice() else {
        panic!("one original home obligation")
    };
    let DebtPayload::Home(home) = &candidate.payload else {
        panic!("original home debt")
    };
    let original = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    assert_eq!(home.home, original.request);
    assert_eq!(home.receipt.as_ref(), Some(&original.receipt));
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(candidate, "fixture-worker", at, at + 60_000)
        .await
        .unwrap()
    else {
        panic!("claim the original home debt")
    };
    assert_eq!(
        writer
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-home-absence".into(),
                },
                at
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
}
