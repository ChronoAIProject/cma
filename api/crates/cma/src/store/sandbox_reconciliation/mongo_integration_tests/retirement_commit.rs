use super::*;
use crate::sandbox::native_retire::{RetirementOutcome, RetirementPublication};
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition};
use layer2_core::{sandbox_shard_id, OutboxStatus};
use mongodb::bson::DateTime;
use std::time::Duration;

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
            let (sandbox, children) = retirement::seed(&store, segmented).await;
            let child = &children[0];
            let history = store.agent_log(&child.id, 0, 100).await.unwrap();
            let parent_history = store.sandbox_events(&sandbox.id, 0, 100).await.unwrap();
            let request = retirement::request(&sandbox);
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
            let fault =
                doc! {"configureFailPoint":"failCommand", "mode":{"times":times},"data":data};
            admin
                .database("admin")
                .run_command(fault.clone())
                .await
                .unwrap();
            let mut wakes = 0;
            let outcome = store
                .seal_retirement_with_wake(&request, |_, _| wakes += 1)
                .await;
            disable_failpoint(&admin).await;
            let outcome = if matches!(mode, "uncommitted" | "abort") {
                assert!(
                    matches!(outcome, Err(SandboxStoreError::Unavailable(_))),
                    "{mode}: {outcome:?}"
                );
                assert_eq!(wakes, 0);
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
                    store.sandbox_events(&sandbox.id, 0, 100).await.unwrap(),
                    parent_history
                );
                store
                    .seal_retirement_with_wake(&request, |_, _| wakes += 1)
                    .await
                    .unwrap()
            } else {
                outcome.unwrap()
            };
            let RetirementOutcome::Sealed(receipt) = outcome else {
                panic!("the original admission must be confirmed exactly once");
            };
            assert_eq!(wakes, 1);
            assert_eq!(
                store.get_agent(&child.id).await.unwrap().unwrap().status,
                AgentStatus::Deleted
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
            assert_eq!(
                restarted
                    .seal_retirement_with_wake(&request, |_, _| {})
                    .await
                    .unwrap(),
                RetirementOutcome::Replayed(receipt.clone())
            );
            let target = retirement::target(&receipt);
            let publication_at = DateTime::now().timestamp_millis();
            let retention = Duration::from_secs(60);
            assert_eq!(
                restarted
                    .publish_retirement(&target, publication_at, retention)
                    .await
                    .unwrap(),
                RetirementPublication::Pending
            );
            settle_original_home(&restarted, &sandbox, publication_at).await;
            if matches!(mode, "committed" | "uncommitted") {
                admin.database("admin").run_command(fault).await.unwrap();
            }
            let terminal = restarted
                .publish_retirement(&target, publication_at, retention)
                .await;
            disable_failpoint(&admin).await;
            let terminal = if mode == "uncommitted" {
                assert!(
                    matches!(terminal, Err(SandboxStoreError::Unavailable(_))),
                    "{terminal:?}"
                );
                let current = restarted.get_sandbox(&sandbox.id).await.unwrap().unwrap();
                assert_eq!(current.status, SandboxStatus::Retiring);
                restarted
                    .publish_retirement(&target, publication_at, retention)
                    .await
                    .unwrap()
            } else {
                terminal.unwrap()
            };
            assert!(matches!(terminal, RetirementPublication::Retired { .. }));
            assert_eq!(
                restarted
                    .publish_retirement(&target, publication_at + 1000, retention)
                    .await
                    .unwrap(),
                terminal
            );
            let events = restarted.sandbox_events(&sandbox.id, 0, 100).await.unwrap();
            assert_eq!(&events[..parent_history.len()], parent_history);
            assert_eq!(
                events
                    .iter()
                    .filter(|event| matches!(
                        event.kind,
                        SandboxEventKind::StatusChanged {
                            from: SandboxStatus::Retiring,
                            to: SandboxStatus::Retired
                        }
                    ))
                    .count(),
                1
            );
            assert_eq!(restarted.agent_log(&child.id, 0, 100).await.unwrap(), logs);
            client.database(&name).drop().await.unwrap();
        }
    }
}

pub(super) async fn settle_original_home(store: &MongoSandboxStore, parent: &Sandbox, at: i64) {
    let writer = store.outbox_debts();
    let candidates = writer
        .due_in(&[sandbox_shard_id(parent.id.as_str())], at, 10)
        .await
        .unwrap();
    let [candidate] = candidates.as_slice() else {
        panic!("expected one original home obligation");
    };
    let DebtPayload::Home(target) = &candidate.payload else {
        panic!("expected a confirmed home attachment");
    };
    let original = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    assert_eq!(target.home, original.request);
    assert_eq!(target.receipt.as_ref(), Some(&original.receipt));
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(candidate, "fixture-debt-worker", at, at + 60_000)
        .await
        .unwrap()
    else {
        panic!("expected the winner to claim the original home debt");
    };
    assert_eq!(
        writer
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-original-home-absence".into()
                },
                at
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_finality_child_write_invalidates_transaction_snapshot() {
    use crate::store::sandbox_transactions::{atomic_retire::seal_in_transaction, ApplyError};

    for segmented in [false, true] {
        let (client, name, store) = database().await;
        let (sandbox, children) = retirement::seed(&store, segmented).await;
        let request = retirement::request(&sandbox);
        let mut session = client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        store
            .agents
            .find_one(doc! {"_id":children[1].id.as_str()})
            .session(&mut session)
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

        let attempted = seal_in_transaction(&store, &mut session, &request).await;
        assert!(matches!(attempted, Err(ApplyError::Driver(error)) if is_transient(&error)));
        session.abort_transaction().await.unwrap();
        assert_eq!(
            store.get_sandbox(&sandbox.id).await.unwrap(),
            Some(sandbox.clone())
        );
        assert_eq!(
            store.get_agent(&child.id).await.unwrap(),
            Some(child.clone())
        );

        assert!(matches!(
            store
                .seal_retirement_with_wake(&request, |_, _| {})
                .await
                .unwrap(),
            RetirementOutcome::Sealed(_)
        ));
        let retired = store.get_agent(&child.id).await.unwrap().unwrap();
        assert_eq!(retired.revision, child.revision + 1);
        assert_eq!(retired.status, AgentStatus::Deleted);
        client.database(&name).drop().await.unwrap();
    }
}
