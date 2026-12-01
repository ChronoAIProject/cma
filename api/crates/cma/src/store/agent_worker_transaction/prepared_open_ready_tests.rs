use super::*;
use crate::store::native_prepared::tests::open_ready_fixture::{completion, hierarchy};
use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;
use layer2_core::sandbox::store::{
    AgentLogStore, AgentStore, AgentWorkerStore, PreparedAgentOpenContext, SandboxStore,
    WorkspaceStore,
};
use layer2_core::sandbox::AgentStatus;

mod commit_acknowledgement;
mod snapshot;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn c3b_shard_claim_and_ready_replay_preserve_lineage() {
    use crate::store::agent_admission::mongo_integration_tests::c3b_startup_fixture;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{
        AgentStartupPublication, AgentStartupReady, AgentWorkDiscovery, StartupWorkFilter,
    };
    let (client, name, store, admission, command_id) = c3b_startup_fixture("scoped_ready").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let bucket = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let local = [bucket];
    let foreign = [(bucket + 1) % layer2_core::SHARD_BUCKET_COUNT];
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &local,
        placement_revision: 1,
    };
    let unrelated = WorkScope {
        buckets: &foreign,
        ..scope
    };
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    assert!(store
        .due_in(&unrelated, now, None, 1, filter)
        .await
        .unwrap()
        .candidates
        .is_empty());
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    assert_eq!(page.candidates.len(), 1);
    let candidate = &page.candidates[0];
    assert_eq!(candidate.sandbox_id, agent.sandbox_id);
    assert_eq!(candidate.shard_id, bucket);
    let stale = WorkScope {
        placement_revision: scope.placement_revision + 1,
        ..scope
    };
    assert!(store
        .claim_in(&stale, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .is_none());
    assert!(store
        .claim_in(&unrelated, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .is_none());
    let claim = store
        .claim_in(&scope, candidate, now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    assert_eq!(claim.lease.op_fence, 1);
    assert_eq!(claim.worktree.id, admission.worktree_id);
    assert_eq!(
        claim.first_command.as_ref().unwrap().envelope.command_id,
        command_id
    );
    let proof = AgentStartupReady {
        agent_id: agent.id.clone(),
        effect_key: claim
            .lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .to_string(),
        authority_fence: claim.lease.op_fence,
        runtime_generation: 1,
        conversation_id: "fixture-conversation".into(),
        worktree_path: claim.worktree.path.clone(),
        worktree_branch: claim.worktree.branch.clone(),
        worktree_base_commit: claim.workspace.resolved_commit.clone().unwrap(),
    };
    let at = layer2_core::rfc3339_at(now);
    let publish = |claim| store.publish_startup_ready(claim, &proof, &at);
    let mut wrong_epoch = claim.clone();
    wrong_epoch.receiver_epoch = Some(2);
    assert!(store
        .startup_custody(&wrong_epoch, None)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        publish(&wrong_epoch).await.unwrap(),
        AgentStartupPublication::Superseded
    );
    publish_startup_with_lost_acknowledgement(&name, &claim, &proof, &at).await;
    assert_eq!(
        publish(&claim).await.unwrap(),
        AgentStartupPublication::Replayed
    );
    assert_eq!(
        publish(&wrong_epoch).await.unwrap(),
        AgentStartupPublication::Superseded
    );
    let mut wrong = claim.clone();
    wrong.first_command.as_mut().unwrap().envelope.command_id =
        layer2_core::ids::AgentCommandId("cmd_wrong".into());
    assert_eq!(
        publish(&wrong).await.unwrap(),
        AgentStartupPublication::Superseded
    );
    let mut wrong_lineage = proof.clone();
    wrong_lineage.conversation_id = "another-conversation".into();
    assert_eq!(
        store
            .publish_startup_ready(&claim, &wrong_lineage, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded,
    );
    let command = store
        .agent_commands
        .find_one(doc! {"_id": command_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.get_str("status").ok(), Some("queued"));
    assert_eq!(command.get_i64("startup_release_fence").ok(), Some(1));
    use layer2_core::sandbox::agent_io::{AgentCommandWorkerStore, CommandClaimRequest};
    let command_now = std::time::SystemTime::now();
    let advanced = store
        .claim_next_command(CommandClaimRequest {
            agent_id: agent.id.clone(),
            holder: "fixture-command-worker".into(),
            now: layer2_core::rfc3339_at(command_now),
            expires_at: layer2_core::rfc3339_at(command_now + std::time::Duration::from_secs(5)),
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(advanced.receipt.envelope.command_id, command_id);
    assert!(advanced.work.lease.is_some());
    assert_eq!(
        publish(&claim).await.unwrap(),
        AgentStartupPublication::Replayed
    );
    store
        .agent_commands
        .update_one(
            doc! {"_id": command_id.as_str()},
            doc! {"$unset": {"startup_release_fence": ""}},
        )
        .await
        .unwrap();
    assert_eq!(
        publish(&claim).await.unwrap(),
        AgentStartupPublication::Unresolved
    );
    store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$inc": {"op_lease.op_fence": 1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(
        publish(&claim).await.unwrap(),
        AgentStartupPublication::StaleFence
    );
    client.database(&name).drop().await.unwrap();
}

async fn publish_startup_with_lost_acknowledgement(
    database: &str,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
    proof: &layer2_core::sandbox::store::AgentStartupReady,
    appended_at: &str,
) {
    use layer2_core::sandbox::store::AgentStartupPublication;
    use mongodb::{
        event::command::CommandEvent, event::EventHandler, options::ClientOptions, Client,
    };
    use std::sync::{Arc, Mutex};
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .expect("CHRONO_TEST_MONGODB_FAILPOINT_URI must name the disposable replica set");
    let app = format!("{database}_lost_ack");
    let trace = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&trace);
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command_name == "commitTransaction"
                || event.command.get_bool("startTransaction").ok() == Some(true)
            {
                captured.lock().unwrap().push((
                    event.command_name,
                    event.command.get_document("lsid").unwrap().clone(),
                    event.command.get_i64("txnNumber").unwrap(),
                ));
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::audit_handles(&client, database);
    let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 10_i32},
            "data": {
                "failCommands": ["commitTransaction"], "appName": &app,
                "writeConcernError": {"code": 50_i32, "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected startup commit acknowledgement loss"},
            },
        })
        .await
        .unwrap();
    let result = store.publish_startup_ready(claim, proof, appended_at).await;
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(result.unwrap(), AgentStartupPublication::Replayed);
    let trace = trace.lock().unwrap();
    let started = &trace[0];
    let commits = trace
        .iter()
        .filter(|(name, ..)| name == "commitTransaction")
        .collect::<Vec<_>>();
    assert!(commits.len() >= 5);
    assert!(commits
        .iter()
        .all(|(_, session, transaction)| *session == started.1 && *transaction == started.2));
    assert_eq!(
        trace
            .iter()
            .filter(|(_, session, transaction)| *session == started.1 && *transaction == started.2)
            .count(),
        commits.len() + 1
    );
}

async fn fixture() -> (
    mongodb::Client,
    String,
    MongoSandboxStore,
    Agent,
    PreparedAgentOpenContext,
) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_prepared_open_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (agent, sandbox, workspace, worktree) = hierarchy(&store).await;
    (
        client,
        name,
        store,
        agent,
        PreparedAgentOpenContext {
            sandbox,
            workspace,
            worktree,
        },
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_is_atomic_and_restart_keeps_fresh_connection_pending() {
    let (client, name, store, agent, observed) = fixture().await;
    let done = completion(&agent, &observed.worktree);
    assert!(matches!(
        store.commit_agent_work(done.clone()).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert!(store
        .commit_prepared_agent_open_ready(done.clone(), observed.clone())
        .await
        .unwrap());
    for (collection, id) in [
        (&store.sandboxes, observed.sandbox.id.as_str()),
        (&store.workspaces, observed.workspace.id.as_str()),
        (&store.worktrees, observed.worktree.id.as_str()),
        (&store.native_prepared, observed.sandbox.id.as_str()),
    ] {
        let value = collection.find_one(doc! {"_id":id}).await.unwrap().unwrap();
        assert_eq!(value.get_i64("agent_prepared_open_ready_fence").unwrap(), 1);
    }
    drop(store);
    let restarted = MongoSandboxStore::open(&client, &name).await.unwrap();
    let ready = restarted.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(ready, done.agent);
    assert_eq!(ready.work.step, AgentWorkStep::PublishConnection);
    let request = AgentConnectionRecoveryCandidate::from_agent(&ready)
        .unwrap()
        .restart_request(done.appended_at.clone());
    assert_eq!(
        restarted
            .schedule_agent_connection_recovery(request)
            .await
            .unwrap(),
        layer2_core::sandbox::store::AgentConnectionRecoveryOutcome::AlreadyScheduled
    );
    assert!(!restarted
        .commit_prepared_agent_open_ready(done.clone(), observed)
        .await
        .unwrap());
    let logs = restarted
        .agent_log(&agent.id, agent.conversation.last_seq, 10)
        .await
        .unwrap();
    assert_eq!(
        logs.iter().map(|log| log.kind.clone()).collect::<Vec<_>>(),
        done.agent_logs
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_refuses_changed_observation_receipt_ownership_and_parent() {
    let (client, name, store, agent, observed) = fixture().await;
    for case in 0..9 {
        let mut observed = observed.clone();
        let mut done = completion(&agent, &observed.worktree);
        match case {
            0 => observed.sandbox.runtime.as_mut().unwrap().boot_id = Some("d".repeat(32)),
            1 => {
                observed
                    .sandbox
                    .lifecycle
                    .home
                    .as_mut()
                    .unwrap()
                    .request
                    .volume_id = "foreign".into()
            }
            2 => observed.workspace.revision += 1,
            3 => observed.worktree.revision += 1,
            4 => done.agent.work.receipts[2].request_sha256 = "d".repeat(64),
            5 => done.agent.conversation.conversation_id = Some("foreign".into()),
            6 => done.fence += 1,
            7 => done.agent.profile.revision += 1,
            _ => observed.sandbox.credential.delivered = false,
        }
        assert!(
            !matches!(
                store.commit_prepared_agent_open_ready(done, observed).await,
                Ok(true)
            ),
            "case {case}"
        );
    }
    for (collection, id) in [
        (&store.sandboxes, observed.sandbox.id.as_str()),
        (&store.workspaces, observed.workspace.id.as_str()),
        (&store.worktrees, observed.worktree.id.as_str()),
        (&store.native_prepared, observed.sandbox.id.as_str()),
    ] {
        collection
            .update_one(
                doc! {"_id":id},
                doc! {"$set":{"owned_workspace_cleanup_admission_v1":{}}},
            )
            .await
            .unwrap();
        assert!(matches!(
            store
                .commit_prepared_agent_open_ready(
                    completion(&agent, &observed.worktree),
                    observed.clone()
                )
                .await,
            Err(SandboxStoreError::Conflict)
        ));
        collection
            .update_one(
                doc! {"_id":id},
                doc! {"$unset":{"owned_workspace_cleanup_admission_v1":""}},
            )
            .await
            .unwrap();
    }
    let mut changed = observed.workspace.clone();
    changed.revision += 1;
    store
        .save_workspace(observed.workspace.revision, changed)
        .await
        .unwrap();
    assert!(matches!(
        store
            .commit_prepared_agent_open_ready(
                completion(&agent, &observed.worktree),
                observed.clone()
            )
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_parent_write_conflicts_after_snapshot_read() {
    let (client, name, store, agent, observed) = fixture().await;
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    scope
        .find_one(&store.sandboxes, doc! {"_id":observed.sandbox.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let mut parent = observed.sandbox.clone();
    parent
        .begin_pause("2026-09-05T00:00:00Z".into(), None)
        .unwrap();
    store
        .save_sandbox(observed.sandbox.revision, parent)
        .await
        .unwrap();
    assert!(
        matches!(apply_publication_observed(&store,&completion(&agent,&observed.worktree),Some(&observed),None,&mut publication_history::AttemptHistory::default(),PublicationGuards::default(),scope).await,Err(ApplyError::Driver(error)) if is_transient(&error))
    );
    session.abort_transaction().await.unwrap();
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_unknown_commit_requires_complete_atomic_evidence() {
    let (client, name, store, agent, observed) = fixture().await;
    let done = completion(&agent, &observed.worktree);
    let mut session = client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let rolled_back = apply_publication_observed(
        &store,
        &done,
        Some(&observed),
        None,
        &mut publication_history::AttemptHistory::default(),
        PublicationGuards::default(),
        scope,
    )
    .await
    .unwrap_or_else(|_| panic!("valid prepared publication"));
    session.abort_transaction().await.unwrap();
    assert!(
        !super::super::agent_worker_reconcile::reconcile_publication(&store, &rolled_back)
            .await
            .unwrap()
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let receipt = apply_publication_observed(
        &store,
        &done,
        Some(&observed),
        None,
        &mut publication_history::AttemptHistory::default(),
        PublicationGuards::default(),
        scope,
    )
    .await
    .unwrap_or_else(|_| panic!("valid prepared publication"));
    session.commit_transaction().await.unwrap();
    let at = session.operation_time().unwrap();
    assert!(
        super::super::agent_worker_reconcile::reconcile_publication_after_unknown(
            &store, &receipt, at
        )
        .await
        .unwrap()
    );
    let mut wrong = receipt.clone();
    wrong.worktree.as_mut().unwrap().branch = "foreign".into();
    assert!(
        !super::super::agent_worker_reconcile::reconcile_publication_after_unknown(
            &store, &wrong, at
        )
        .await
        .unwrap()
    );
    let mut wrong = receipt.clone();
    wrong.logs[0].kind = layer2_core::sandbox::AgentLogKind::Deleted;
    assert!(matches!(
        super::super::agent_worker_reconcile::reconcile_publication_after_unknown(
            &store, &wrong, at
        )
        .await,
        Err(SandboxStoreError::SequenceConflict)
    ));
    assert_eq!(receipt.agent.status, AgentStatus::Ready);
    client.database(&name).drop().await.unwrap();
}
