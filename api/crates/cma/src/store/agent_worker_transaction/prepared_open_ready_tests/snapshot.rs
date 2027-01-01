use super::*;
use crate::store::schema::DOCUMENT_SCHEMA_VERSION;
use cma_core_store::agent_worker_transaction::publication_parents::fence_prepared_open;
use mongodb::{event::command::CommandEvent, event::EventHandler, options::ClientOptions, Client};
use std::sync::{Arc, Mutex};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_fences_each_supported_parent_envelope() {
    use layer2_core::sandbox::store::WorkAuthorityProtocol::RenewedV1;

    for (sandbox_version, workspace_version) in
        [(1_i64, 1_i64), (3, 1), (1, 3), (3, 3), (4, 1), (4, 3)]
    {
        let (client, name, store, agent, mut observed) = fixture().await;
        let open_proof = proof(&agent, &observed.worktree);
        let workspace_before_change = store
            .get_workspace(&agent.workspace_id)
            .await
            .unwrap()
            .unwrap();
        {
            let sandbox = &mut observed.sandbox;
            let previous = sandbox.revision;
            sandbox.work.authority_protocol = (sandbox_version == 3).then_some(RenewedV1);
            if sandbox_version == 4 {
                let reservation = store
                    .native_prepared
                    .find_one(doc! {"_id": sandbox.id.as_str(), "state": "claimed"})
                    .await
                    .unwrap()
                    .unwrap();
                let payload = reservation
                    .get_document("record")
                    .unwrap()
                    .get_document("payload")
                    .unwrap();
                sandbox.work.prepared_installation_digest = Some(
                    payload
                        .get_str("installed_request_sha256")
                        .unwrap()
                        .to_owned(),
                );
            } else {
                // Prepared admission normally installs the version-4 proof.
                sandbox.work.prepared_installation_digest = None;
            }
            sandbox.revision += 1;
            store.save_sandbox(previous, sandbox.clone()).await.unwrap();
        }
        if workspace_version == 3 {
            let workspace = &mut observed.workspace;
            let previous = workspace.revision;
            workspace.work.authority_protocol = Some(RenewedV1);
            workspace.revision += 1;
            store
                .save_workspace(previous, workspace.clone())
                .await
                .unwrap();
        }
        // Independent benign parent revision updates remain eligible when the
        // publication carries the newly observed parent.
        let mut newer = observed.sandbox.clone();
        newer.revision += 1;
        newer.updated_at = "2026-09-05T00:01:00Z".into();
        store
            .save_sandbox(observed.sandbox.revision, newer.clone())
            .await
            .unwrap();
        let done = completion(&agent, &observed.worktree);
        assert!(matches!(
            store
                .commit_prepared_agent_open_ready(done.clone(), observed.clone(), &open_proof,)
                .await,
            Err(SandboxStoreError::Conflict) | Ok(false)
        ));
        assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
        observed.sandbox = newer;
        if workspace_version == 3 {
            // The parallel Workspace read can complete before the Sandbox read.
            // A second reader of the same Sandbox cannot certify this context.
            let mixed = PreparedAgentOpenContext {
                sandbox: store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap(),
                workspace: workspace_before_change,
                worktree: observed.worktree.clone(),
            };
            let rejected = store
                .commit_prepared_agent_open_ready(done.clone(), mixed, &open_proof)
                .await;
            assert!(matches!(
                rejected,
                Err(SandboxStoreError::Conflict) | Ok(false)
            ));
            assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
        }
        assert!(store
            .commit_prepared_agent_open_ready(done.clone(), observed.clone(), &open_proof)
            .await
            .unwrap());
        assert!(!store
            .commit_prepared_agent_open_ready(done.clone(), observed.clone(), &open_proof)
            .await
            .unwrap());
        let row = store
            .agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let fence = i64::try_from(agent.operation_lease().unwrap().op_fence).unwrap();
        assert_eq!(
            row.get_document("op_lease").unwrap(),
            &doc! {"op_fence": fence}
        );
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().unwrap(),
            done.agent
        );
        for (collection, id, schema) in [
            (
                &store.sandboxes,
                observed.sandbox.id.as_str(),
                sandbox_version,
            ),
            (
                &store.workspaces,
                observed.workspace.id.as_str(),
                workspace_version,
            ),
            (&store.worktrees, observed.worktree.id.as_str(), 1),
            (&store.native_prepared, observed.sandbox.id.as_str(), 1),
        ] {
            let row = collection
                .find_one(doc! {"_id": id})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                row.get_i64("document_schema_version").unwrap(),
                schema,
                "{} for parent schemas ({sandbox_version}, {workspace_version})",
                collection.name(),
            );
            assert_eq!(
                row.get_i64("agent_prepared_open_ready_fence").unwrap(),
                1,
                "{} for parent schemas ({sandbox_version}, {workspace_version})",
                collection.name(),
            );
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_cannot_publish_after_its_sandbox_begins_pause() {
    super::startup::assert_pause_fences_startup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_preserves_an_independent_parent_renewal() {
    use layer2_core::sandbox::store::SandboxWorkerStore;
    let (client, name, store, agent, mut observed) = fixture().await;
    let open_proof = proof(&agent, &observed.worktree);
    let now = layer2_core::now_rfc3339();
    let until = crate::store::sandbox_mongo_integration_tests::work_lease_deadline();
    // Active parents have no queued ordinary work under numbered admission.
    // Establish the retained ordinary claim that this renewal must preserve.
    let previous = observed.sandbox.revision;
    observed
        .sandbox
        .work
        .claim("parent-worker".into(), &now, until)
        .unwrap();
    observed.sandbox.revision += 1;
    store
        .save_sandbox(previous, observed.sandbox.clone())
        .await
        .unwrap();
    observed.sandbox = store
        .get_sandbox(&observed.sandbox.id)
        .await
        .unwrap()
        .unwrap();
    let independent = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let successor = MongoSandboxStore::open(&independent, &name).await.unwrap();
    let requested =
        layer2_core::rfc3339_at(std::time::SystemTime::now() + std::time::Duration::from_secs(120));
    let extended = successor
        .renew_sandbox_work(&observed.sandbox, &now, &requested)
        .await
        .unwrap()
        .unwrap();
    assert!(extended > observed.sandbox.work.lease.as_ref().unwrap().expires_at);
    assert!(store
        .commit_prepared_agent_open_ready(
            completion(&agent, &observed.worktree),
            observed.clone(),
            &open_proof
        )
        .await
        .unwrap());
    let parent = successor
        .get_sandbox(&observed.sandbox.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent.work.lease.as_ref().unwrap().expires_at, extended);
    assert_eq!(parent.revision, observed.sandbox.revision);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_reads_eligibility_once_inside_its_publication_transaction() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let captured = trace.clone();
    let name = format!("cma_prepared_snapshot_{}", uuid::Uuid::new_v4().simple());
    let database = name.clone();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.db == database && event.command_name == "find" {
                let command = event.command;
                captured.lock().unwrap().push((
                    command.get_str("find").unwrap().to_owned(),
                    command.get_document("lsid").ok().cloned(),
                    command.get_i64("txnNumber").ok(),
                    command.get_bool("autocommit").ok(),
                ));
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (agent, sandbox, workspace, worktree) = hierarchy(&store).await;
    let observed = PreparedAgentOpenContext {
        sandbox,
        workspace,
        worktree,
    };
    let open_proof = proof(&agent, &observed.worktree);
    trace.lock().unwrap().clear();
    assert!(store
        .commit_prepared_agent_open_ready(
            completion(&agent, &observed.worktree),
            observed,
            &open_proof
        )
        .await
        .unwrap());
    let commands = trace.lock().unwrap().clone();
    let relevant: Vec<_> = commands
        .iter()
        .filter(|(collection, ..)| {
            collection.as_str() == store.agents.name()
                || collection.as_str() == store.native_prepared.name()
        })
        .collect();
    // Eligibility consumes the first Agent/preparation pair once. The shared
    // complete-log audit then rereads the Agent to check integrity/quarantine;
    // that read must remain in the very same publication snapshot as well.
    assert_eq!(relevant.len(), 3);
    assert_eq!(relevant[0].0, store.agents.name());
    assert_eq!(relevant[1].0, store.native_prepared.name());
    assert_eq!(relevant[2].0, store.agents.name());
    let (_, session, transaction, autocommit) = relevant[0];
    assert!(session.is_some() && transaction.is_some());
    assert_eq!(*autocommit, Some(false));
    for (_, read_session, read_transaction, read_autocommit) in &commands {
        assert_eq!(read_session, session);
        assert_eq!(read_transaction, transaction);
        assert_eq!(*read_autocommit, Some(false));
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_ineligible_snapshot_leaves_all_publication_records_unchanged() {
    let (client, name, store, agent, observed) = fixture().await;
    let open_proof = proof(&agent, &observed.worktree);
    let mut incompatible = observed.clone();
    incompatible.sandbox.credential.delivered = false;
    let collections = [
        &store.agents,
        &store.sandboxes,
        &store.workspaces,
        &store.worktrees,
        &store.native_prepared,
        &store.agent_log,
        &store.sandbox_events,
    ];
    let mut before = Vec::new();
    for collection in collections {
        use futures_util::TryStreamExt;
        before.push(
            collection
                .find(doc! {})
                .sort(doc! {"_id": 1})
                .await
                .unwrap()
                .try_collect::<Vec<Document>>()
                .await
                .unwrap(),
        );
    }
    assert!(!store
        .commit_prepared_agent_open_ready(
            completion(&agent, &observed.worktree),
            incompatible,
            &open_proof
        )
        .await
        .unwrap());
    for (collection, expected) in collections.into_iter().zip(before) {
        use futures_util::TryStreamExt;
        let current = collection
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .await
            .unwrap()
            .try_collect::<Vec<Document>>()
            .await
            .unwrap();
        assert_eq!(
            current,
            expected,
            "{} changed during ineligible publication",
            collection.name()
        );
    }
    client.database(&name).drop().await.unwrap();
}

/// Hold the observed parents and the preparation at this revision.
async fn fence_open(
    store: &MongoSandboxStore,
    agent: &Agent,
    observed: &PreparedAgentOpenContext,
    revision: u64,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let prepared = (crate::store::native_prepared::COLLECTION, revision);
    let read_sandbox = crate::store::sandboxes::read_sandbox;
    let written = (agent, &observed.worktree);
    fence_prepared_open(
        store.core(),
        written,
        observed,
        prepared,
        read_sandbox,
        session,
    )
    .await
    .map_err(ApplyError::from)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_preparation_write_conflicts_with_the_consumed_snapshot() {
    let (client, name, store, agent, observed) = fixture().await;
    let mut session = client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    let revision = prepared_open_ready::proof_revision(&store, &agent, &observed, &mut session)
        .await
        .unwrap()
        .expect("eligible preparation");
    store
        .native_prepared
        .update_one(
            doc! {"_id": observed.sandbox.id.as_str()},
            doc! {"$inc": {"revision": 1_i64, "record.payload.revision": 1_i64}},
        )
        .await
        .unwrap();
    assert!(matches!(
        fence_open(&store, &agent, &observed, revision, &mut session).await,
        Err(ApplyError::Driver(error)) if is_transient(&error)
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_open_ready_refuses_a_worktree_schema_changed_after_snapshot() {
    let (client, name, store, agent, observed) = fixture().await;
    let open_proof = proof(&agent, &observed.worktree);
    let peer = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let worktrees = peer
        .database(&name)
        .collection::<Document>(store.worktrees.name());
    let tree_id = observed.worktree.id.as_str();
    let future_schema = DOCUMENT_SCHEMA_VERSION + 1;
    let done = completion(&agent, &observed.worktree);
    let mut session = client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    let revision = prepared_open_ready::proof_revision(&store, &agent, &observed, &mut session)
        .await
        .unwrap()
        .expect("eligible preparation");

    assert_eq!(
        worktrees
            .update_one(
                doc! {"_id": tree_id, "document_schema_version": DOCUMENT_SCHEMA_VERSION},
                doc! {"$set": {"document_schema_version": future_schema}},
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    assert!(matches!(
        fence_open(&store, &agent, &observed, revision, &mut session).await,
        Err(ApplyError::Driver(error)) if is_transient(&error)
    ));
    session.abort_transaction().await.unwrap();
    assert!(matches!(
        store
            .commit_prepared_agent_open_ready(done, observed.clone(), &open_proof)
            .await,
        Err(SandboxStoreError::Corrupt(message))
            if message.starts_with("unsupported document schema version ")
    ));
    let persisted = worktrees
        .find_one(doc! {"_id": tree_id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        persisted.get_i64("document_schema_version").unwrap(),
        future_schema
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    for (collection, id) in [
        (&store.sandboxes, observed.sandbox.id.as_str()),
        (&store.workspaces, observed.workspace.id.as_str()),
        (&store.worktrees, tree_id),
        (&store.native_prepared, observed.sandbox.id.as_str()),
    ] {
        let row = collection
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        assert!(!row.contains_key("agent_prepared_open_ready_fence"));
    }
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn assert_parent_write_conflicts_after_snapshot_read() {
    use crate::store::sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause};
    let (client, name, store, agent, observed) = fixture().await;
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    scope
        .find_one(&store.sandboxes, doc! {"_id":observed.sandbox.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let mut pause = client.start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut pause)
        .await
        .unwrap();
    let (pausing, lease) = store
        .stage_retained_pause(
            &mut pause,
            &observed.sandbox,
            RetainedPause {
                operation_id: "prepared-ready-parent-race",
                owner_member: "open-worker",
                owner_epoch: 1,
                at: "2026-09-05T00:00:00Z",
                cause: RetainedPauseCause::Manual,
                notice: None,
            },
        )
        .await
        .unwrap();
    pause.commit_transaction().await.unwrap();
    assert_eq!(pausing.status, layer2_core::sandbox::SandboxStatus::Pausing);
    assert_eq!(pausing.in_flight_operation(), Some(&lease));
    assert!(
        matches!(apply_publication_observed(&store,&completion(&agent,&observed.worktree),Some((&observed, &proof(&agent, &observed.worktree))),None,&mut publication_history::AttemptHistory::default(),PublicationGuards::default(),scope).await,Err(ApplyError::Driver(error)) if is_transient(&error))
    );
    session.abort_transaction().await.unwrap();
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    assert!(matches!(
        store
            .commit_prepared_agent_open_ready(
                completion(&agent, &observed.worktree),
                observed.clone(),
                &proof(&agent, &observed.worktree),
            )
            .await,
        Err(SandboxStoreError::Conflict) | Ok(false)
    ));
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    client.database(&name).drop().await.unwrap();
}
