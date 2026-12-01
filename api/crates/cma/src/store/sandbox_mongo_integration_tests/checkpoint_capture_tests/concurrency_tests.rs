use super::super::background_checkpoint_tests::{
    mutation as export_mutation, parent as export_parent, parent_with_id as export_parent_with_id,
    propose_export,
};
use super::*;
use crate::store::sandbox_mongo_integration_tests::work_lease_deadline;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn agent_writer_claims_preserve_concurrent_log_and_title_updates() {
    use layer2_core::sandbox::{AgentTitle, AgentTitleStore};

    use crate::store::child_writer_claims::{persist, ChildWriterClaim};

    let (client, name) = database("capture_claim_agent_cas").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    for kind in ["log", "title"] {
        let (parent, _, mut agent) = capture_fixture(&store, &format!("claim_cas_{kind}")).await;
        let revision = agent.revision;
        agent.work = AgentWorkState::new(AgentWorkStep::CloseProcess, NOW.into());
        agent
            .work
            .claim("writer".into(), NOW, MINUTE.into())
            .unwrap();
        agent.revision += 1;
        if kind == "log" {
            store
                .append_agent_log(
                    &agent.id,
                    NOW.into(),
                    AgentLogKind::ConversationOpened {
                        conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                        runtime_generation: 1,
                    },
                )
                .await
                .unwrap();
        } else {
            store
                .set_user_agent_title(
                    &agent.id,
                    &AgentTitle::new("Updated title").unwrap(),
                    NOW.into(),
                )
                .await
                .unwrap();
        }
        let current = store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(current.revision, revision + u64::from(kind == "title"));
        assert_eq!(
            persist(&store, revision, ChildWriterClaim::Agent(Box::new(agent))).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(store.get_agent(&current.id).await.unwrap(), Some(current));
        let stored_parent = store
            .sandboxes
            .find_one(doc! { "_id": parent.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        assert!(!stored_parent.contains_key("runtime_writer_claim_fence"));
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn offline_export_and_runtime_writer_race_preserves_the_winning_parent_revision() {
    let (client, name) = database("offline_export_writer_race").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    for index in 0..16 {
        let mut parent = export_parent_with_id(&format!("sbx_export_writer_race_{index}"));
        parent.work =
            SandboxWorkState::new(SandboxWorkStep::WaitForCredentialRotation, MINUTE.into());
        store.create_sandbox(parent.clone()).await.unwrap();
        let agent = ready_agent(&parent, &format!("agt_export_writer_race_{index}"));
        let proposed = propose_export(&parent, &agent);
        let (export, writer) = tokio::join!(
            store.commit_sandbox_lifecycle(export_mutation(&parent, proposed.clone())),
            peer.claim_sandbox_work(&parent.id, "writer", MINUTE.into(), work_lease_deadline()),
        );
        let writer = writer.unwrap().unwrap();
        let stored = peer.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert_eq!(stored, writer);
        assert_eq!(stored.work.lease.as_ref().unwrap().holder, "writer");
        match export {
            Ok(()) => {
                assert_eq!(stored.revision, parent.revision + 2);
                assert_eq!(
                    stored.lifecycle.background_checkpoint,
                    proposed.lifecycle.background_checkpoint
                );
            }
            Err(SandboxStoreError::Conflict) => {
                assert_eq!(stored.revision, parent.revision + 1);
                assert!(stored.lifecycle.background_checkpoint.is_none());
                assert_eq!(
                    peer.commit_sandbox_lifecycle(export_mutation(&parent, proposed))
                        .await,
                    Err(SandboxStoreError::Conflict)
                );
            }
            result => panic!("unexpected export result {result:?}"),
        }
        assert!(peer
            .sandbox_events(&parent.id, 0, 20)
            .await
            .unwrap()
            .is_empty());
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn child_writer_claims_invalidate_an_old_export_transaction_snapshot() {
    let (client, name) = database("capture_parent_fence").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    for kind in ["agent", "workspace"] {
        let mut parent = export_parent_with_id(&format!("sbx_export_fence_{kind}"));
        parent.name = format!("export-fence-{kind}");
        store.create_sandbox(parent.clone()).await.unwrap();
        let mut agent = ready_agent(&parent, &format!("agt_export_fence_{kind}"));
        let mut workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "project");
        store.create_workspace(workspace.clone()).await.unwrap();
        insert_agent(&store, &agent, NOW).await;
        let next = propose_export(&parent, &agent);
        let mut session = client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let old = store
            .sandboxes
            .find_one(doc! { "_id": parent.id.as_str() })
            .session(&mut session)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(old.get_i64("revision").unwrap(), parent.revision as i64);

        if kind == "agent" {
            let revision = agent.revision;
            agent.work = AgentWorkState::new(AgentWorkStep::CloseProcess, NOW.into());
            agent.revision += 1;
            store.save_agent(revision, agent.clone()).await.unwrap();
            assert!(store
                .claim_agent_work(&agent.id, "writer", NOW.into(), MINUTE.into())
                .await
                .unwrap()
                .is_some());
        } else {
            let revision = workspace.revision;
            workspace.status = WorkspaceStatus::Removing;
            workspace.work = WorkspaceWorkState::new(WorkspaceWorkStep::Remove, NOW.into());
            workspace.revision += 1;
            store
                .save_workspace(revision, workspace.clone())
                .await
                .unwrap();
            assert!(store
                .claim_workspace_work(&workspace.id, "writer", NOW.into(), work_lease_deadline())
                .await
                .unwrap()
                .is_some());
        }
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap(),
            Some(parent.clone())
        );
        let fields = crate::store::sandboxes::sandbox_replacement_fields(&next).unwrap();
        let error = store
            .sandboxes
            .update_one(
                doc! { "_id": parent.id.as_str(), "revision": parent.revision as i64 },
                doc! { "$set": fields },
            )
            .session(&mut session)
            .await
            .unwrap_err();
        assert!(is_transient(&error));
        let _ = session.abort_transaction().await;
        assert!(store
            .get_sandbox(&parent.id)
            .await
            .unwrap()
            .unwrap()
            .lifecycle
            .background_checkpoint
            .is_none());
        let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
        peer.commit_sandbox_lifecycle(export_mutation(&parent, next.clone()))
            .await
            .unwrap();
        assert_eq!(peer.get_sandbox(&parent.id).await.unwrap(), Some(next));
        let parent_row = peer
            .sandboxes
            .find_one(doc! {"_id": parent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(parent_row.get_i64("runtime_writer_claim_fence").unwrap(), 1);
        assert!(peer
            .sandbox_events(&parent.id, 0, 20)
            .await
            .unwrap()
            .is_empty());
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn offline_export_and_child_writer_claims_reconcile_ambiguous_commits_once() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let app_name = format!("cma-capture-claim-{suffix}");
    let name = format!("cma_capture_claim_{suffix}");
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app_name.clone());
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = export_parent();
    store.create_sandbox(parent.clone()).await.unwrap();
    let agent = ready_agent(&parent, "agt_ambiguous_export");
    insert_agent(&store, &agent, NOW).await;
    let next = propose_export(&parent, &agent);
    let request = export_mutation(&parent, next.clone());
    let events = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
    ambiguous_commits(&admin, &app_name).await;
    let result = store.commit_sandbox_lifecycle(request.clone()).await;
    disable_failpoint(&admin).await;
    result.unwrap();
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(peer.get_sandbox(&parent.id).await.unwrap(), Some(next));
    assert_eq!(peer.get_agent(&agent.id).await.unwrap(), Some(agent));
    assert_eq!(
        peer.commit_sandbox_lifecycle(request).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        peer.sandbox_events(&parent.id, 0, 10).await.unwrap(),
        events
    );

    for kind in ["agent", "workspace"] {
        let (parent, mut workspace, mut agent) =
            capture_fixture(&store, &format!("ambiguous_{kind}")).await;
        let claimed = if kind == "agent" {
            let revision = agent.revision;
            agent.work = AgentWorkState::new(AgentWorkStep::CloseProcess, NOW.into());
            agent.revision += 1;
            store.save_agent(revision, agent.clone()).await.unwrap();
            ambiguous_commits(&admin, &app_name).await;
            store
                .claim_agent_work(&agent.id, "writer", NOW.into(), MINUTE.into())
                .await
                .map(|row| row.map(|row| row.revision))
        } else {
            let revision = workspace.revision;
            workspace.status = WorkspaceStatus::Removing;
            workspace.work = WorkspaceWorkState::new(WorkspaceWorkStep::Remove, NOW.into());
            workspace.revision += 1;
            store
                .save_workspace(revision, workspace.clone())
                .await
                .unwrap();
            ambiguous_commits(&admin, &app_name).await;
            store
                .claim_workspace_work(&workspace.id, "writer", NOW.into(), work_lease_deadline())
                .await
                .map(|row| row.map(|row| row.revision))
        };
        disable_failpoint(&admin).await;
        assert_eq!(claimed.unwrap(), Some(3));
        let parent = store
            .sandboxes
            .find_one(doc! { "_id": parent.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(parent.get_i64("runtime_writer_claim_fence").unwrap(), 1);
    }
    client.database(&name).drop().await.unwrap();
}

async fn ambiguous_commits(admin: &Client, app_name: &str) {
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": { "times": 5_i32 },
            "data": {
                "failCommands": ["commitTransaction"],
                "appName": app_name,
                "writeConcernError": {
                    "code": 50_i32,
                    "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected ambiguous checkpoint writer authority",
                },
            },
        })
        .await
        .unwrap();
}

async fn disable_failpoint(admin: &Client) {
    admin
        .database("admin")
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .expect("disable failpoint before assertions");
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn generic_sandbox_saves_cannot_create_or_erase_offline_export_custody() {
    let (client, name) = database("offline_export_generic_guard").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = export_parent();
    store.create_sandbox(parent.clone()).await.unwrap();
    let agent = ready_agent(&parent, "agt_export_generic_guard");
    insert_agent(&store, &agent, NOW).await;
    let current = propose_export(&parent, &agent);
    assert_generic_save_rejected(&store, &parent, current.clone()).await;
    store
        .commit_sandbox_lifecycle(export_mutation(&parent, current.clone()))
        .await
        .unwrap();
    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        peer.get_sandbox(&current.id).await.unwrap().as_ref(),
        Some(&current)
    );
    let mut erased = current.clone();
    erased.lifecycle.background_checkpoint = None;
    erased.revision += 1;
    assert_generic_save_rejected(&peer, &current, erased).await;
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn assert_generic_save_rejected(
    store: &MongoSandboxStore,
    current: &Sandbox,
    next: Sandbox,
) {
    let events = store.sandbox_events(&current.id, 0, 10).await.unwrap();
    assert_eq!(
        store.save_sandbox(current.revision, next.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store
            .commit(SandboxTransaction::SaveSandboxAndAppend {
                command_revival: None,
                released_runtime: None,
                expected_revision: current.revision,
                sandbox: Box::new(next),
                event_at: NOW.into(),
                event: SandboxEventKind::CheckpointSealed {
                    object_reference: "fixture-checkpoint".into(),
                },
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&current.id).await.unwrap(),
        Some(current.clone())
    );
    assert_eq!(
        store.sandbox_events(&current.id, 0, 10).await.unwrap(),
        events
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_writer_claims_require_persisted_parent_authority() {
    let (client, name) = database("writer_missing_parent").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = active_sandbox("sbx_missing_writer_parent");
    let mut agent = ready_agent(&parent, "agt_missing_writer_parent");
    agent.work = AgentWorkState::new(AgentWorkStep::CloseProcess, NOW.into());
    insert_agent(&store, &agent, NOW).await;
    let workspace = workspace(&parent, agent.workspace_id.as_str(), "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    assert_eq!(
        store
            .claim_agent_work(&agent.id, "writer", NOW.into(), MINUTE.into())
            .await,
        Err(SandboxStoreError::NotFound)
    );
    assert_eq!(
        store
            .claim_workspace_work(&workspace.id, "writer", NOW.into(), work_lease_deadline())
            .await,
        Err(SandboxStoreError::NotFound)
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );
    client.database(&name).drop().await.unwrap();
}
