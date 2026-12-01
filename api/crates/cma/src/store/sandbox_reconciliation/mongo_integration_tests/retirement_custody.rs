use super::*;
use crate::sandbox::native_retire::{RetirementOutcome, RetirementPublication};
use crate::store::native_retirement_action::fence_obligation;
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, WriteDisposition};
use layer2_core::{sandbox_shard_id, OutboxStatus};
use mongodb::bson::DateTime;
use std::time::Duration;

async fn seed(store: &MongoSandboxStore, segmented: bool) -> (Sandbox, [Agent; 2]) {
    let member = store
        .seed_native_retirement_fixture("sbx_retirement_custody")
        .await;
    let parent = store
        .get_sandbox(&member.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let mut child = ready_agent(&parent, "agt_retirement_custody");
    child.conversation.last_seq = 2;
    store
        .agents
        .insert_one(crate::store::agents::agent_document(&child).unwrap())
        .await
        .unwrap();
    for (index, kind) in [
        AgentLogKind::Created {
            workspace_id: child.workspace_id.clone(),
            worktree_id: child.worktree_id.clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: child.conversation.conversation_id.clone().unwrap(),
            runtime_generation: 1,
        },
    ]
    .into_iter()
    .enumerate()
    {
        let entry = AgentLogEntry {
            agent_id: child.id.clone(),
            seq: index as u64 + 1,
            appended_at: BEFORE.into(),
            kind,
        };
        store
            .agent_log
            .insert_one(crate::store::agent_log::log_document(&entry).unwrap())
            .await
            .unwrap();
    }
    if segmented {
        let db = store.client.database(&store.agents.namespace().db);
        crate::store::agent_log_segments::schema::migrate(&db)
            .await
            .unwrap();
        crate::store::migrations::agent_log_source_keys::prepare_for_test(&db).await;
        child = scoped::admit(store, &child, 0).await;
    }
    let sibling = ready_agent(&parent, "agt_retirement_sibling");
    insert_agent(store, &sibling, BEFORE).await;
    (parent, [child, sibling])
}

fn request(parent: &Sandbox) -> RetireRequest<'_> {
    RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-retirement",
        member: "fixture-manager",
        now_ms: DateTime::now().timestamp_millis(),
    }
}

fn target(receipt: &RetirementReceipt) -> RetireTarget<'_> {
    RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    }
}

async fn settle_original_home(store: &MongoSandboxStore, parent: &Sandbox, at: i64) {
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

fn external_debt(child: &Agent) -> Agent {
    let mut next = child.clone();
    next.revision += 1;
    next.work.cleanup_debt.push(AgentCleanupDebt {
        effect: AgentEffect::CloseProcess,
        operation_id: "fixture-concurrent-external-work".into(),
        request_sha256: "c".repeat(64),
    });
    next
}

async fn fault_client(label: &str) -> (Client, Client, String, String) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let name = format!("retirement_{label}_{suffix}");
    let app = format!("retirement-{label}-{suffix}");
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    (admin, Client::with_options(options).unwrap(), name, app)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_reachable_close_retry_checks_claim_and_child_preimage() {
    for segmented in [false, true] {
        let (client, name, store) = database().await;
        let (parent, children) = retirement::seed(&store, segmented).await;
        let before = &children[0];
        let mut newer = before.clone();
        newer.revision += 1;
        newer.updated_at = OBSERVED.into();
        store
            .save_agent(before.revision, newer.clone())
            .await
            .unwrap();
        let history = store.agent_log(&before.id, 0, 100).await.unwrap();
        let request = retirement::request(&parent);
        let result = store
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap();
        let retired = store.get_agent(&before.id).await.unwrap().unwrap();
        assert_eq!(retired.status, AgentStatus::Deleted);
        assert_eq!(retired.revision, newer.revision + 1);
        let logs = store.agent_log(&before.id, 0, 100).await.unwrap();
        assert_eq!(&logs[..history.len()], history);
        assert_eq!(
            store.save_agent(before.revision, newer).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            store
                .seal_retirement_with_wake(&request, |_, _| {})
                .await
                .unwrap(),
            RetirementOutcome::Replayed(result.receipt().clone())
        );
        assert_eq!(store.get_agent(&before.id).await.unwrap(), Some(retired));
        assert_eq!(store.agent_log(&before.id, 0, 100).await.unwrap(), logs);
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_rejects_late_settlement_under_the_original_debt_claim() {
    let (client, name, store) = database().await;
    let (parent, _) = retirement::seed(&store, false).await;
    let request = retirement::request(&parent);
    let sealed = store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap();
    let target = retirement::target(sealed.receipt());
    let writer = store.outbox_debts();
    let bucket = [sandbox_shard_id(parent.id.as_str())];
    let at = request.now_ms;
    let due = writer.due_in(&bucket, at, 10).await.unwrap();
    let [original] = due.as_slice() else {
        panic!("expected the original home debt");
    };
    let ClaimOutcome::Claimed(old) = writer
        .claim_in(original, "first-worker", at, at + 1_000)
        .await
        .unwrap()
    else {
        panic!("expected the original claim");
    };
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    let takeover_at = DateTime::now().timestamp_millis();
    let due = writer.due_in(&bucket, takeover_at, 10).await.unwrap();
    let [same_debt] = due.as_slice() else {
        panic!("expected the original home debt after claim expiry");
    };
    assert_eq!(original.debt_key, same_debt.debt_key);
    assert_eq!(original.payload, same_debt.payload);
    let ClaimOutcome::Claimed(current) = writer
        .claim_in(
            same_debt,
            "replacement-worker",
            takeover_at,
            takeover_at + 60_000,
        )
        .await
        .unwrap()
    else {
        panic!("expected the replacement claim");
    };
    let evidence = || AttemptResult::Settled {
        evidence_id: "fixture-exact-home-absence".into(),
    };
    assert_eq!(
        writer
            .finish_claim(&old, evidence(), takeover_at)
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    let retention = Duration::from_secs(60);
    assert_eq!(
        store
            .publish_retirement(&target, takeover_at, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(
        writer
            .finish_claim(&current, evidence(), takeover_at)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert!(matches!(
        store
            .publish_retirement(&target, takeover_at, retention)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_custody_fences_earlier_and_prestarted_child_writers() {
    for writer_wins in [true, false] {
        let (client, name, store) = database().await;
        let (parent, children) = retirement::seed(&store, false).await;
        let request = retirement::request(&parent);
        let child = &children[1];
        let mut later = ready_agent(&parent, "agt_retirement_race");
        later.conversation.last_seq = 0;
        let mut writer = client.start_session().await.unwrap();
        start_transaction(&mut writer).await.unwrap();
        let row = store
            .sandboxes
            .find_one(doc! {"_id": parent.id.as_str()})
            .session(&mut writer)
            .await
            .unwrap()
            .unwrap();
        assert!(!row.contains_key("retirement_seal"));

        if writer_wins {
            assert!(fence_obligation(&store, &parent.id, &mut writer)
                .await
                .unwrap());
            writer.commit_transaction().await.unwrap();
            let mut updated = child.clone();
            updated.revision += 1;
            updated.updated_at = OBSERVED.into();
            store
                .save_agent(child.revision, updated.clone())
                .await
                .unwrap();
            store
                .seal_retirement_with_wake(&request, |_, _| {})
                .await
                .unwrap();
            assert_eq!(
                store.get_agent(&child.id).await.unwrap().unwrap().revision,
                updated.revision + 1
            );
        } else {
            store
                .seal_retirement_with_wake(&request, |_, _| {})
                .await
                .unwrap();
            let result = fence_obligation(&store, &parent.id, &mut writer).await;
            assert!(matches!(result, Err(error) if is_transient(&error)));
            let _ = writer.abort_transaction().await;
            assert_eq!(
                store.create_agent(later.clone()).await,
                Err(SandboxStoreError::Conflict)
            );
            assert!(store.get_agent(&later.id).await.unwrap().is_none());
            let after = store.get_agent(&child.id).await.unwrap().unwrap();
            assert_eq!(after.status, AgentStatus::Deleted);
            assert_eq!(after.revision, child.revision + 1);
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_custody_reconciles_admission_and_atomically_releases_dispatched_action() {
    for committed in [false, true] {
        let (admin, client, name, app) = fault_client("custody").await;
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let (parent, children) = retirement::seed(&store, committed).await;
        let request = retirement::request(&parent);
        let mut data = doc! {"failCommands":["commitTransaction"],"appName":app};
        if committed {
            data.insert("writeConcernError", doc!{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"simulated lost custody acknowledgement"});
        } else {
            data.insert("errorCode", 50_i32);
            data.insert("errorLabels", ["UnknownTransactionCommitResult"]);
        }
        admin
            .database("admin")
            .run_command(
                doc! {"configureFailPoint":"failCommand","mode":{"times":5_i32},"data":data},
            )
            .await
            .unwrap();
        let attempted = store.seal_retirement_with_wake(&request, |_, _| {}).await;
        disable_failpoint(&admin).await;
        let restarted = MongoSandboxStore::open(&client, &name).await.unwrap();
        let sealed = if committed {
            let result = attempted.unwrap();
            assert_eq!(
                restarted
                    .seal_retirement_with_wake(&request, |_, _| {})
                    .await
                    .unwrap(),
                RetirementOutcome::Replayed(result.receipt().clone())
            );
            result
        } else {
            assert!(matches!(attempted, Err(SandboxStoreError::Unavailable(_))));
            assert_eq!(
                restarted.get_sandbox(&parent.id).await.unwrap(),
                Some(parent.clone())
            );
            assert_eq!(
                restarted.get_agent(&children[0].id).await.unwrap(),
                Some(children[0].clone())
            );
            restarted
                .seal_retirement_with_wake(&request, |_, _| {})
                .await
                .unwrap()
        };
        let target = retirement::target(sealed.receipt());
        let now = DateTime::now().timestamp_millis();
        let retention = Duration::from_secs(60);
        assert_eq!(
            restarted
                .publish_retirement(&target, now, retention)
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        retirement_commit::settle_original_home(&restarted, &parent, now).await;
        assert!(matches!(
            restarted
                .publish_retirement(&target, now, retention)
                .await
                .unwrap(),
            RetirementPublication::Retired { .. }
        ));
        let after = restarted.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert!(after.runtime.is_none());
        assert!(after.lifecycle.home.as_ref().unwrap().released);
        assert_eq!(
            restarted
                .get_agent(&children[0].id)
                .await
                .unwrap()
                .unwrap()
                .status,
            AgentStatus::Deleted
        );
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_custody_does_not_retry_an_uncertain_transaction_body() {
    let (admin, client, name, app) = fault_client("mixed-labels").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, children) = retirement::seed(&store, false).await;
    let request = retirement::request(&parent);
    let mut new_child = ready_agent(&parent, "agt_retirement_aborted");
    new_child.conversation.last_seq = 0;
    let before_events = store.sandbox_events(&parent.id, 0, 100).await.unwrap();
    let before_log = store.agent_log(&children[0].id, 0, 100).await.unwrap();
    for operation in ["seal", "attach"] {
        admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand",
                "mode": {"times": 1_i32},
                "data": {
                    "failCommands": ["update"],
                    "appName": &app,
                    "errorCode": 112_i32,
                    "errorLabels": ["UnknownTransactionCommitResult", "TransientTransactionError"],
                },
            })
            .await
            .unwrap();
        let result = if operation == "seal" {
            store
                .seal_retirement_with_wake(&request, |_, _| {
                    panic!("uncertain body woke retirement")
                })
                .await
                .map(|_| ())
        } else {
            store.create_agent(new_child.clone()).await
        };
        disable_failpoint(&admin).await;
        assert!(
            matches!(result, Err(SandboxStoreError::Unavailable(_))),
            "{operation}: {result:?}"
        );
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap(),
            Some(parent.clone())
        );
        assert_eq!(store.get_agent(&new_child.id).await.unwrap(), None);
        assert_eq!(
            store.get_agent(&children[0].id).await.unwrap(),
            Some(children[0].clone())
        );
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 100).await.unwrap(),
            before_events
        );
        assert_eq!(
            store.agent_log(&children[0].id, 0, 100).await.unwrap(),
            before_log
        );
    }
    client.database(&name).drop().await.unwrap();
}
