//! The actual facade persists admission, restarts safely and retains its parent.
use super::*;
#[path = "agent_lifecycle_canary_worker_tests.rs"]
mod canary_worker;
#[path = "agent_lifecycle_image_retirement_tests.rs"]
mod image_retirement;
#[path = "agent_lifecycle_repository_preflight_tests.rs"]
mod repository_preflight;
#[path = "agent_lifecycle_template_tests.rs"]
mod templates;
use crate::store::MongoProfileStore;
use layer2_core::sandbox::store::{
    AgentProvenanceStore, AgentStore, InMemorySandboxStore, SandboxStore, WorkspaceStore,
    WorktreeStore,
};
use layer2_core::sandbox::AgentStatus;
use mongodb::bson::{doc, Document};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn personal_account_authority_is_not_persisted_in_lifecycle_capabilities() {
    fixture::personal_account_authority_is_not_persisted_in_lifecycle_capabilities().await;
}

fn work(record: &crate::store::LifecycleRecord, existing: bool) -> ProvisionInput {
    ProvisionInput {
        creation_fence: None,
        behavior: record.input.behavior,
        first_message: validation::admitted_first_message(&record.input),
        request: record.input.request.clone(),
        runtime_image: None,
        capacity: layer3_adapter::SandboxCapacity::default(),
        limits: record.input.captured_limits(),
        sandbox_availability: record.input.sandbox_availability,
        key: record.key.clone(),
        lease: record.lease().unwrap(),
        existing_sandbox_id: existing.then(|| record.sandbox_id.clone()).flatten(),
        existing_agent_id: existing.then(|| record.agent_id.clone()).flatten(),
        actor: record.input.actor.clone(),
        canary_profiles: None,
        repository_access_pin: None,
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn admitted_session_guidance_survives_retry_after_selection_is_disabled() {
    fixture::admitted_session_guidance_survives_retry_after_selection_is_disabled().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c1b_ordinary_create_replays_parent_readiness_timeout() {
    parent_readiness_timeout_replay(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn early_create_replays_parent_readiness_timeout() {
    parent_readiness_timeout_replay(true).await;
}

async fn parent_readiness_timeout_replay(early: bool) {
    use crate::agent_lifecycle::progress::parent_wait_fixture::*;
    use axum::http::StatusCode;
    use layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let (client, mut samples) = client(&uri).await;
    let db = client.database(&format!(
        "cma_parent_wait_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let operations = Arc::new(MongoAgentLifecycleStore::open(&db).await.unwrap());
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(MongoProfileStore::open(&client, db.name()).await.unwrap());
    let service = fixture::facade_with_limit(
        store.clone(),
        profiles.clone(),
        operations.clone(),
        2,
        Ready,
    );
    let _slots = service.hold_worker_slots().await;
    let app = fixture::creation_routes(&db, store.clone(), profiles.clone(), service.clone()).await;
    let (status, body) = submit(&app).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let id = body["id"].as_str().unwrap();
    let rows = db.collection::<Document>("agent_lifecycle_operations");
    let raw = || rows.find_one(doc! { "_id": id });
    assert!(!raw()
        .await
        .unwrap()
        .unwrap()
        .contains_key("parent_ready_deadline_at"));
    if !early {
        let workspace = fixture::seed(&store).await;
        bind_pending(&store, &workspace.sandbox_id).await;
        rows.update_one(
            doc! { "_id": id },
            doc! { "$set": {
                "input.behavior": "legacy", "sandbox_id": workspace.sandbox_id.as_str()
            } },
        )
        .await
        .unwrap();
    }

    let original = run_claim(&service, id, &mut samples, 180).await;
    assert_eq!(
        original.deadline.timestamp_millis() - original.now.timestamp_millis(),
        600_000
    );
    let owner = SubjectId::new("owner");
    let record = || operations.read_for_owner(&owner, id);
    let admitted = record().await.unwrap().unwrap();
    assert_eq!(admitted.status, "queued");
    let sandbox_id = SandboxId(admitted.sandbox_id.clone().unwrap());
    bind_pending(&store, &sandbox_id).await;
    let page = Default::default();
    let list_agents = || store.list_agents(&owner, &page);
    let list_workspaces = || store.list_workspaces(&sandbox_id, &page);
    let workspaces = list_workspaces().await.unwrap().items;
    let agents = list_agents().await.unwrap().items;
    assert_eq!(workspaces.len(), 1);
    assert_eq!(agents.len(), usize::from(early));

    let replacement =
        fixture::facade_with_limit(store.clone(), profiles, operations.clone(), 2, Ready);
    for (at, slice) in [(185, 180), (375, 180), (575, 25)] {
        move_claim_clock(&rows, id, at).await;
        let sample = run_claim(&replacement, id, &mut samples, slice).await;
        assert!(
            sample.deadline.timestamp_millis() - sample.now.timestamp_millis()
                <= 600_000 - at * 1000
        );
        let row = raw().await.unwrap().unwrap();
        assert_eq!(
            *row.get_datetime("parent_ready_deadline_at").unwrap(),
            sample.deadline
        );
        assert_eq!(
            row.get_str("status").unwrap(),
            if at < 575 { "queued" } else { "failed" }
        );
    }

    assert_timeout_receipt(&app, &rows, id).await;
    let failed = record().await.unwrap().unwrap();
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.sandbox_id, admitted.sandbox_id);
    assert_eq!(failed.agent_id, admitted.agent_id);
    assert_eq!(list_workspaces().await.unwrap().items, workspaces);
    assert_eq!(list_agents().await.unwrap().items, agents);
    assert!(operations.claim(id).await.unwrap().is_none());
    db.drop().await.unwrap();
}

async fn bind_pending(store: &InMemorySandboxStore, id: &SandboxId) {
    let mut sandbox = store.get_sandbox(id).await.unwrap().unwrap();
    sandbox.status = SandboxStatus::Provisioning;
    sandbox.credential.delivered = false;
    sandbox
        .runtime
        .get_or_insert(layer2_core::sandbox::RuntimeBinding {
            runtime_id: "fixture-runtime".into(),
            boot_id: None,
            runtime_version: "4".into(),
            provision_generation: None,
            bound_at: sandbox.updated_at.clone(),
        });
    sandbox.revision += 1;
    store
        .save_sandbox(sandbox.revision - 1, sandbox)
        .await
        .unwrap();
}

async fn assert_timeout_receipt(
    app: &axum::Router,
    rows: &mongodb::Collection<Document>,
    id: &str,
) {
    let row = rows.find_one(doc! { "_id": id }).await.unwrap().unwrap();
    let message = concat!(
        "Setup timed out while waiting for the Sandbox and workspace. ",
        "Check your existing Sandbox and Agent before starting another task. ",
        "If setup is still incomplete, contact support with setup operation ID "
    );
    assert_eq!(row.get_str("error").unwrap(), format!("{message}{id}."));
    let receipt = row.get_document("terminal_receipt").unwrap();
    assert_eq!(receipt.get_i32("status").unwrap(), 409);
    let expected = receipt.get_binary_generic("body").unwrap();
    let error_body = std::str::from_utf8(expected).unwrap();
    assert!(error_body.contains(&format!("setup operation ID {id}")));
    for _ in 0..2 {
        let (status, body) =
            crate::agent_lifecycle::progress::parent_wait_fixture::submit(app).await;
        assert_eq!(status, axum::http::StatusCode::CONFLICT);
        assert_eq!(body.as_ref(), expected.as_slice());
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn contextual_facade_restarts_one_agent_without_new_parents_and_rechecks_authority() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let (client, mut samples) =
        crate::agent_lifecycle::progress::parent_wait_fixture::client(&uri).await;
    let db = client.database(&format!(
        "cma_workspace_lifecycle_test_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let operations = Arc::new(MongoAgentLifecycleStore::open(&db).await.unwrap());
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(MongoProfileStore::open(&client, db.name()).await.unwrap());
    let workspace = fixture::seed(&store).await;
    let sandbox_id = &workspace.sandbox_id;
    let original_parent = store.get_sandbox(sandbox_id).await.unwrap().unwrap();
    let service = fixture::facade(store.clone(), profiles.clone(), operations.clone());
    // Drive the leased continuation explicitly to control crash/restart boundaries.
    let _slots = service.hold_worker_slots().await;
    let owner = fixture::context("owner");
    let caller = &owner.caller;
    let actor = Some(&owner);
    let subject = &caller.subject;
    let rows = db.collection::<Document>("agent_lifecycle_operations");
    let request = request(
        json!({"name":"Second Agent","workspace_id":workspace.id.as_str(),"profile":{"model":"model","permissions":{"services":["github"]}}}),
    );
    for context in [fixture::context("foreign"), fixture::context("reader")] {
        assert!(matches!(
            service
                .create(
                    &context.caller,
                    Some(&context),
                    None,
                    request.clone(),
                    "forbidden"
                )
                .await,
            Err(AgentLifecycleProvisioningError::Forbidden)
        ));
    }
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 0);
    assert_profile_counts(&db, 0).await;
    let receipt = service
        .create(caller, actor, None, request.clone(), "original")
        .await
        .unwrap();
    let claimed = operations.claim(&receipt.id).await.unwrap().unwrap();
    assert_eq!(
        claimed.input.request.workspace_id.as_deref(),
        Some(workspace.id.as_str())
    );
    assert_eq!(claimed.input.actor.as_ref(), Some(&owner.actor));
    assert_eq!(
        claimed.input.setup_message,
        Some(validation::setup_message(&request))
    );

    let provision = service.provision(caller, work(&claimed, false));
    tokio::pin!(provision);
    let starting = tokio::select! {
        result = &mut provision => panic!("returned before Agent readiness: {result:?}"),
        agent = async {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let Some(agent) = store.list_agents(subject, &Default::default()).await.unwrap().items.into_iter().next() { break agent; }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }).await.unwrap()
        } => agent,
    };
    assert_eq!(starting.status, AgentStatus::Starting);
    let first_message = starting.conversation.first_message.as_ref();
    assert_eq!(
        first_message.map(|message| &message.text),
        claimed.input.setup_message.as_ref()
    );
    assert_eq!(starting.workspace_id, workspace.id);
    assert_eq!(starting.sandbox_id, original_parent.id);
    assert!(
        tokio::time::timeout(Duration::from_millis(30), &mut provision)
            .await
            .is_err()
    );
    let record = || operations.read_for_owner(subject, &receipt.id);
    let progress = record().await.unwrap().unwrap();
    for phase in ["sandbox_ready", "workspace_runtime", "key_scope_ready"] {
        assert!(
            progress
                .events
                .iter()
                .any(|event| event.phase == phase && event.status == "ready"),
            "{phase} must be visible before Agent startup finishes"
        );
    }
    assert_eq!(progress.phase, "agent_startup");
    for (status, present) in [("running", true), ("ready", false)] {
        assert_eq!(
            progress
                .events
                .iter()
                .any(|event| event.phase == "agent_startup" && event.status == status),
            present,
        );
    }
    let mut ready = starting.clone();
    ready.conversation.conversation_id = Some("original-conversation".into());
    ready.conversation.runtime_generation = Some(1);
    ready
        .transition(AgentStatus::Ready, layer2_core::now_rfc3339(), None)
        .unwrap();
    store.save_agent(starting.revision, ready).await.unwrap();
    let created_id = tokio::time::timeout(Duration::from_secs(5), &mut provision)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(created_id, starting.id.as_str());
    let completed = record().await.unwrap().unwrap();
    assert_eq!(completed.events.len(), 8);
    assert_eq!(completed.events.last().unwrap().phase, "agent_startup");
    assert_eq!(completed.events.last().unwrap().status, "ready");
    let reopened_operations = Arc::new(MongoAgentLifecycleStore::open(&db).await.unwrap());
    let reopened_profiles = Arc::new(MongoProfileStore::open(&client, db.name()).await.unwrap());
    let restarted = fixture::facade(
        store.clone(),
        reopened_profiles.clone(),
        reopened_operations.clone(),
    );
    let _slots = restarted.hold_worker_slots().await;
    // A crash before persisting the Agent id also recovers the original origin.
    assert_eq!(
        restarted
            .provision(caller, work(&claimed, false))
            .await
            .unwrap(),
        created_id
    );
    let recorded = reopened_operations
        .read_for_owner(subject, &receipt.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recorded.agent_id.as_deref(), Some(created_id.as_str()));
    assert_eq!(
        restarted
            .provision(caller, work(&recorded, true))
            .await
            .unwrap(),
        created_id
    );
    let replay = restarted
        .create(caller, actor, None, request.clone(), "original")
        .await
        .unwrap();
    assert_eq!(replay.id, receipt.id);
    let lease = recorded.lease().unwrap();
    bind_pending(&store, sandbox_id).await;
    let mut ready = store.get_sandbox(sandbox_id).await.unwrap().unwrap();
    ready.status = SandboxStatus::Active;
    ready.revision += 1;
    rows.update_one(
        doc! { "_id": &receipt.id },
        vec![doc! { "$set": {
            "parent_ready_deadline_at": { "$add": ["$$NOW", 25_000_i64] }
        } }],
    )
    .await
    .unwrap();
    let started = tokio::time::Instant::now();
    let wait =
        || restarted.wait_for_agent_workspace(caller, sandbox_id, &lease, Some(&workspace.id));
    let ready_just_before_deadline = async {
        use tokio::time::{advance, pause, resume, Instant};
        let receive = tokio::time::timeout(Duration::from_secs(3), samples.recv());
        let sample = receive.await.unwrap().unwrap();
        let millis = sample.deadline.timestamp_millis() - sample.now.timestamp_millis();
        let deadline = started + Duration::from_millis(millis as u64);
        pause();
        advance(deadline - Duration::from_millis(375) - Instant::now()).await;
        // Give the pending Mongo progress read time to finish while Tokio is paused.
        let drive_until = std::time::Instant::now() + Duration::from_millis(100);
        while std::time::Instant::now() < drive_until {
            tokio::task::yield_now().await;
        }
        advance(Duration::from_millis(125)).await;
        store.save_sandbox(ready.revision - 1, ready).await.unwrap();
        advance(Duration::from_millis(260)).await;
        resume();
    };
    let (result, ()) = tokio::join!(wait(), ready_just_before_deadline);
    let resolved = result.expect("parent ready 250 ms before the deadline");
    assert_eq!(resolved, workspace.id);
    let expired = mongodb::bson::DateTime::from_millis(0);
    let deadline = doc! { "$set": { "parent_ready_deadline_at": expired } };
    rows.update_one(doc! { "_id": &receipt.id }, deadline)
        .await
        .unwrap();
    assert_eq!(wait().await.unwrap(), workspace.id);
    let operations = &reopened_operations;
    operations.succeed(&lease, &created_id).await.unwrap();
    assert!(operations.parent_ready_budget(&lease).await.is_err());
    let succeeded = AgentLifecycleOperationReader::read(restarted.as_ref(), caller, &receipt.id)
        .await
        .unwrap();
    assert_eq!(succeeded.status, "succeeded");
    assert_eq!(succeeded.agent_id.as_deref(), Some(created_id.as_str()));
    assert_eq!(
        succeeded.events.len(),
        completed.events.len(),
        "recovery must not duplicate progress or reset elapsed times"
    );
    for (original, replayed) in completed.events.iter().zip(&succeeded.events) {
        assert_eq!(original.occurred_at, replayed.occurred_at);
    }
    let page = Default::default();
    let sandboxes = store.list_sandboxes(subject, &page).await.unwrap();
    let workspaces = store.list_workspaces(sandbox_id, &page).await.unwrap();
    let agents = store.list_agents(subject, &page).await.unwrap();
    let worktrees = store.list_worktrees(&workspace.id, &page).await.unwrap();
    assert_eq!(sandboxes.items.len(), 1);
    assert_eq!(workspaces.items.len(), 1);
    assert_eq!(agents.items.len(), 1);
    assert_eq!(worktrees.items.len(), 1);
    assert_profile_counts(&db, 1).await;
    let parent = store.get_sandbox(sandbox_id).await.unwrap().unwrap();
    assert_eq!(parent.credential, original_parent.credential);
    let provenance = store
        .agent_provenance_snapshot(&starting.id)
        .await
        .unwrap()
        .creation_provenance(&starting.id)
        .unwrap();
    assert_eq!(provenance.created_by, Some(owner.actor.clone()));

    // Current ownership and readiness still apply on an already recorded retry,
    // and refusal must happen before another private profile is written.
    let mut foreign_workspace = store.get_workspace(&workspace.id).await.unwrap().unwrap();
    let revision = foreign_workspace.revision;
    foreign_workspace.owner = SubjectId::new("foreign");
    foreign_workspace.revision += 1;
    store
        .save_workspace(revision, foreign_workspace.clone())
        .await
        .unwrap();
    let app =
        fixture::creation_routes(&db, store.clone(), reopened_profiles, restarted.clone()).await;
    fixture::assert_forbidden_creation_replay(app, &request, "original").await;
    assert!(matches!(
        restarted.provision(caller, work(&recorded, true)).await,
        Err(AgentLifecycleProvisioningError::Forbidden)
    ));
    let revision = foreign_workspace.revision;
    foreign_workspace.owner = owner.caller.subject.clone();
    foreign_workspace.status = WorkspaceStatus::Preparing;
    foreign_workspace.revision += 1;
    store
        .save_workspace(revision, foreign_workspace)
        .await
        .unwrap();
    assert!(matches!(
        restarted
            .create(caller, actor, None, request, "new-after-change")
            .await,
        Err(AgentLifecycleProvisioningError::Conflict(_))
    ));
    assert!(matches!(
        restarted.provision(caller, work(&recorded, false)).await,
        Err(AgentLifecycleProvisioningError::Conflict(_))
    ));
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 1);
    assert_profile_counts(&db, 1).await;
    db.drop().await.unwrap();
}

async fn assert_profile_counts(db: &mongodb::Database, expected_agents: u64) {
    for (collection, expected) in [
        ("agent_profiles", expected_agents),
        ("agent_profile_revisions", expected_agents),
        ("workspace_profiles", 0),
        ("workspace_profile_revisions", 0),
        ("sandbox_profiles", 0),
        ("sandbox_profile_revisions", 0),
    ] {
        let rows = db.collection::<Document>(collection);
        let count = rows.count_documents(doc! {}).await.unwrap();
        assert_eq!(
            count, expected,
            "unexpected profile mutation in {collection}"
        );
    }
}

#[path = "agent_lifecycle_release_source_tests.rs"]
mod release_source_tests;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sign_in_wake_rechecks_credentials_and_restores_the_thirty_second_wait() {
    use crate::auth::persistence::{AuthStore, BrowserLogin, SecretDigest};
    use crate::store::{AuthEncryptionKey, MongoAuthStore};
    use repository_preflight::read_operation_when;
    use std::time::SystemTime;

    async fn sign_in(auth: &MongoAuthStore, subject: &SubjectId, tag: &str) {
        let binding = SecretDigest::identify("browser-login", tag);
        let session = BrowserLogin {
            id: SecretDigest::identify("browser-login", &format!("session-{tag}")),
            subject: subject.clone(),
            expires_at: SystemTime::now() + Duration::from_secs(600),
        };
        assert!(auth
            .reserve_browser_login(binding.clone(), session.expires_at)
            .await
            .unwrap());
        assert!(auth
            .complete_browser_login(&binding, session, None)
            .await
            .unwrap());
    }

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!("cma_sign_in_{}", uuid::Uuid::new_v4().simple()));
    let key =
        AuthEncryptionKey::from_base64("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").unwrap();
    let auth = MongoAuthStore::open(&client, db.name(), "fixture", &key)
        .await
        .unwrap();
    let operations = Arc::new(MongoAgentLifecycleStore::open(&db).await.unwrap());
    let profiles = Arc::new(MongoProfileStore::open(&client, db.name()).await.unwrap());
    // This fixture keeps returning SetupRequired even after the browser commits.
    let service = fixture::facade(
        Arc::new(InMemorySandboxStore::default()),
        profiles,
        operations.clone(),
    );
    service.resume_pending_with_sign_ins(auth.sign_in_wakes().unwrap());
    let mut owner = fixture::context("owner");
    owner.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
    let receipt = service
        .create(
            &owner.caller,
            Some(&owner),
            None,
            request(json!({"name": "Example"})),
            "sign-in",
        )
        .await
        .unwrap();
    let first = read_operation_when(&operations, &receipt.id, |row| {
        row.status == "waiting_for_connection"
    })
    .await;
    assert_eq!(first.connection.unwrap().services, ["cma-credentials"]);
    sign_in(&auth, &owner.caller.subject, "first").await;

    // The fixture's ten-second read bound expires before the normal retry.
    let second = read_operation_when(&operations, &receipt.id, |row| {
        row.status == "waiting_for_connection" && row.attempts > first.attempts
    })
    .await;
    assert_eq!(second.attempts, first.attempts + 1);
    assert_eq!(second.connection.unwrap().services, ["cma-credentials"]);
    assert!(second.sandbox_id.is_none() && second.agent_id.is_none());
    assert_eq!(
        second.retry_at.unwrap().timestamp_millis() - second.updated_at.timestamp_millis(),
        30_000
    );

    // A missing hint makes the second wake fail. Simulate expiry of the
    // durable timer and require discovery to keep driving the original wait.
    db.collection::<Document>("agent_lifecycle_operations")
        .drop_index("agent_lifecycle_owner_key")
        .await
        .unwrap();
    sign_in(&auth, &owner.caller.subject, "second").await;
    fixture::release_connection_wait(&db, &receipt.id).await;
    let third = read_operation_when(&operations, &receipt.id, |row| {
        row.status == "waiting_for_connection" && row.attempts > second.attempts
    })
    .await;
    assert_eq!(third.attempts, second.attempts + 1);
    assert!(third.sandbox_id.is_none() && third.agent_id.is_none());
    service
        .drain_handle()
        .drain(Duration::from_secs(5))
        .await
        .unwrap();
    db.drop().await.unwrap();
}
