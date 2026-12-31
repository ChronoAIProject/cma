use super::{retirement_commit::settle_original_home, *};
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication, RetirementReceipt,
};
use layer2_core::sandbox::{AgentCleanupDebt, AgentLogEntry};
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
        let (parent, children) = seed(&store, segmented).await;
        let before = &children[0];
        let mut newer = before.clone();
        newer.revision += 1;
        newer.updated_at = OBSERVED.into();
        let save_preimage =
            |next| scoped::save_retirement_preimage(&store, before, next, segmented);
        save_preimage(newer.clone()).await.unwrap();
        assert_eq!(
            store.get_agent(&before.id).await.unwrap(),
            Some(newer.clone())
        );
        let history = store.agent_log(&before.id, 0, 100).await.unwrap();
        let request = request(&parent);
        let result = store
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap();
        let retired = store.get_agent(&before.id).await.unwrap().unwrap();
        assert_eq!(retired.status, AgentStatus::Deleted);
        assert_eq!(retired.revision, newer.revision + 1);
        let logs = store.agent_log(&before.id, 0, 100).await.unwrap();
        assert_eq!(&logs[..history.len()], history);
        let stale = match segmented {
            true => SandboxStoreError::SequenceConflict,
            false => SandboxStoreError::Conflict,
        };
        assert_eq!(save_preimage(newer).await, Err(stale));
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
async fn retirement_publication_preserves_the_sealed_runtime_and_home_on_a_foreign_fence() {
    let (client, name, store) = database().await;
    let (parent, _) = seed(&store, false).await;
    let request = request(&parent);
    let sealed = store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap();
    let original = target(sealed.receipt());
    let replacement = RetireTarget {
        write_fence: original.write_fence + 1,
        ..target(sealed.receipt())
    };
    let restarted = MongoSandboxStore::open(&client, &name).await.unwrap();
    let before = restarted.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(before.runtime, parent.runtime);
    assert_eq!(before.lifecycle.home, parent.lifecycle.home);
    let now = DateTime::now().timestamp_millis();
    let retention = Duration::from_secs(60);
    assert_eq!(
        restarted
            .publish_retirement(&replacement, now, retention)
            .await
            .unwrap(),
        RetirementPublication::StaleFence
    );
    assert_eq!(
        restarted.get_sandbox(&parent.id).await.unwrap(),
        Some(before)
    );
    assert_eq!(
        restarted
            .publish_retirement(&original, now, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_custody_fences_earlier_and_prestarted_child_writers() {
    use futures_util::TryStreamExt as _;

    for (writer_wins, create) in [(true, true), (true, false), (false, true), (false, false)] {
        let (client, name, store) = database().await;
        let (parent, children) = seed(&store, false).await;
        let request = request(&parent);
        let child = &children[1];
        let next = external_debt(child);
        let mut later = ready_agent(&parent, "agt_retirement_race");
        later.conversation.last_seq = 0;
        let write_child = || async {
            if create {
                store.create_agent(later.clone()).await
            } else {
                store.save_agent(child.revision, next.clone()).await
            }
        };
        let db = client.database(&name);
        let debts = db.collection::<mongodb::bson::Document>(
            cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS,
        );

        if writer_wins {
            write_child().await.unwrap();
            let outcome = store.seal_retirement_with_wake(&request, |_, _| {}).await;
            if create {
                assert!(matches!(outcome, Ok(RetirementOutcome::Sealed(_))));
                let persisted = store.get_agent(&later.id).await.unwrap().unwrap();
                assert_eq!(persisted.status, AgentStatus::Deleted);
                assert_eq!(persisted.revision, later.revision + 1);
                assert_eq!(persisted.sandbox_id, parent.id);
            } else {
                assert_eq!(outcome, Err(SandboxStoreError::Conflict));
                assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(parent));
                assert_eq!(store.get_agent(&child.id).await.unwrap(), Some(next));
                assert_eq!(debts.count_documents(doc! {}).await.unwrap(), 0);
            }
        } else {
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
            let sealed = store
                .seal_retirement_with_wake(&request, |_, _| {})
                .await
                .unwrap();
            let result = store
                .core()
                .fence_retirement_obligation(
                    parent.id.as_str(),
                    &mut writer,
                    crate::store::work_schema::query,
                )
                .await;
            assert!(matches!(result, Err(error) if is_transient(&error)));
            writer.abort_transaction().await.unwrap();

            let before = store.get_sandbox(&parent.id).await.unwrap().unwrap();
            let child_before = store.get_agent(&child.id).await.unwrap().unwrap();
            let history = store.agent_log(&child.id, 0, 100).await.unwrap();
            let events = store.sandbox_events(&parent.id, 0, 100).await.unwrap();
            let debt_rows: Vec<_> = debts
                .find(doc! {})
                .sort(doc! {"_id": 1})
                .await
                .unwrap()
                .try_collect()
                .await
                .unwrap();
            assert!(!debt_rows.is_empty());
            assert_eq!(child_before.status, AgentStatus::Deleted);
            assert_eq!(child_before.revision, child.revision + 1);
            assert_eq!(write_child().await, Err(SandboxStoreError::Conflict));
            if !create {
                assert_eq!(
                    store
                        .save_agent(child_before.revision, external_debt(&child_before))
                        .await,
                    Err(SandboxStoreError::Conflict)
                );
            }
            assert_eq!(store.get_agent(&later.id).await.unwrap(), None);
            assert_eq!(
                store.get_agent(&child.id).await.unwrap(),
                Some(child_before)
            );
            assert_eq!(store.agent_log(&child.id, 0, 100).await.unwrap(), history);
            assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(before));
            assert_eq!(
                store.sandbox_events(&parent.id, 0, 100).await.unwrap(),
                events
            );
            assert_eq!(
                debts
                    .find(doc! {})
                    .sort(doc! {"_id": 1})
                    .await
                    .unwrap()
                    .try_collect::<Vec<_>>()
                    .await
                    .unwrap(),
                debt_rows
            );
            assert_eq!(
                store
                    .seal_retirement_with_wake(&request, |_, _| {})
                    .await
                    .unwrap(),
                RetirementOutcome::Replayed(sealed.receipt().clone())
            );
        }
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_custody_reconciles_admission_and_atomically_releases_dispatched_action() {
    use AgentLogKind::Deleted;
    for committed in [false, true] {
        let (admin, client, name, app) = fault_client("custody").await;
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let (parent, children) = seed(&store, committed).await;
        let mut original_logs = Vec::with_capacity(children.len());
        for child in &children {
            original_logs.push(store.agent_log(&child.id, 0, 100).await.unwrap());
        }
        let request = request(&parent);
        let mut data = doc! {"failCommands":["commitTransaction"],"appName":&app};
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
            for (child, history) in children.iter().zip(&original_logs) {
                assert_eq!(
                    restarted.get_agent(&child.id).await.unwrap().as_ref(),
                    Some(child)
                );
                assert_eq!(
                    &restarted.agent_log(&child.id, 0, 100).await.unwrap(),
                    history
                );
            }
            restarted
                .seal_retirement_with_wake(&request, |_, _| {})
                .await
                .unwrap()
        };
        let target = target(sealed.receipt());
        let now = DateTime::now().timestamp_millis();
        let retention = Duration::from_secs(60);
        assert_eq!(
            restarted
                .publish_retirement(&target, now, retention)
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        settle_original_home(&restarted, &parent, now).await;
        admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": 5_i32},
                "data": {"failCommands": ["commitTransaction"], "appName": &app,
                    "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                        "errmsg": "simulated lost terminal retirement acknowledgement"}},
            })
            .await
            .unwrap();
        let result = restarted.publish_retirement(&target, now, retention).await;
        disable_failpoint(&admin).await;
        let RetirementPublication::Retired { purge_after } = result.unwrap() else {
            panic!("retired under the original seal")
        };
        let restarted = MongoSandboxStore::open(&client, &name).await.unwrap();
        assert_eq!(
            restarted
                .publish_retirement(&target, now + 1000, retention)
                .await
                .unwrap(),
            RetirementPublication::Retired {
                purge_after: purge_after.clone()
            }
        );
        let events = restarted.sandbox_events(&parent.id, 0, 100).await.unwrap();
        let terminal = SandboxEventKind::StatusChanged {
            from: SandboxStatus::Retiring,
            to: SandboxStatus::Retired,
        };
        assert_eq!(
            events.iter().filter(|event| event.kind == terminal).count(),
            1
        );
        let after = restarted.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert_eq!(after.purge_after.as_deref(), Some(purge_after.as_str()));
        assert!(after.runtime.is_none());
        assert!(after.lifecycle.home.as_ref().unwrap().released);
        for (child, history) in children.iter().zip(original_logs) {
            let retired = restarted.get_agent(&child.id).await.unwrap().unwrap();
            assert_eq!(retired.status, AgentStatus::Deleted);
            let logs = restarted.agent_log(&child.id, 0, 100).await.unwrap();
            assert_eq!(&logs[..history.len()], &history);
            let deleted = logs.iter().filter(|entry| entry.kind == Deleted);
            assert_eq!(deleted.count(), 1);
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_custody_does_not_retry_an_uncertain_transaction_body() {
    let (admin, client, name, app) = fault_client("mixed-labels").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, children) = seed(&store, false).await;
    let request = request(&parent);
    let mut new_child = ready_agent(&parent, "agt_retirement_aborted");
    new_child.conversation.last_seq = 0;
    let before_events = store.sandbox_events(&parent.id, 0, 100).await.unwrap();
    let before_log = store.agent_log(&children[0].id, 0, 100).await.unwrap();
    for operation in ["seal", "attach", "add_obligation"] {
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
        let result = match operation {
            "seal" => store
                .seal_retirement_with_wake(&request, |_, _| {
                    panic!("uncertain body woke retirement")
                })
                .await
                .map(|_| ()),
            "attach" => store.create_agent(new_child.clone()).await,
            "add_obligation" => {
                store
                    .save_agent(children[1].revision, external_debt(&children[1]))
                    .await
            }
            _ => unreachable!(),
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
        for child in &children {
            assert_eq!(
                store.get_agent(&child.id).await.unwrap().as_ref(),
                Some(child)
            );
        }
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
