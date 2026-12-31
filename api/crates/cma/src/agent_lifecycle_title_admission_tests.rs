use super::*;
use layer2_core::sandbox::store::{SandboxStore, WorktreeStore};
use layer2_core::sandbox::task_experience::TaskExperiencePolicy;
use layer2_core::sandbox::{Sandbox, Workspace};
use mongodb::bson::{doc, Document};
use tokio::sync::OwnedSemaphorePermit;

struct AdmissionFixture {
    db: mongodb::Database,
    store: Arc<InMemorySandboxStore>,
    profiles: Arc<crate::store::MongoProfileStore>,
    operations: Arc<MongoAgentLifecycleStore>,
    owner: CallerContext,
    sandbox: Sandbox,
    workspace: Workspace,
}

impl AdmissionFixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        assert!(uri.starts_with("mongodb://127.0.0.1:") || uri.starts_with("mongodb://localhost:"));
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let db = client.database(&format!(
            "cma_title_admission_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let operations = Arc::new(MongoAgentLifecycleStore::open(&db).await.unwrap());
        let profiles = Arc::new(
            crate::store::MongoProfileStore::open(&client, db.name())
                .await
                .unwrap(),
        );
        let store = Arc::new(InMemorySandboxStore::default());
        let workspace = fixture::seed(&store).await;
        let sandbox = store
            .get_sandbox(&workspace.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let mut owner = fixture::context("owner");
        owner.caller.authorization =
            Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
        Self {
            db,
            store,
            profiles,
            operations,
            owner,
            sandbox,
            workspace,
        }
    }

    async fn service(
        &self,
        policy: Option<Arc<TaskExperiencePolicy>>,
    ) -> (Arc<InlineAgentLifecycle>, OwnedSemaphorePermit) {
        let operations = Arc::new(MongoAgentLifecycleStore::open(&self.db).await.unwrap());
        let service = fixture::facade(self.store.clone(), self.profiles.clone(), operations);
        let service = if let Some(policy) = policy {
            service.with_task_experience(policy)
        } else {
            service
        };
        let slots = service
            .worker_slots
            .clone()
            .acquire_many_owned(crate::store::DISCOVERY_BATCH as u32)
            .await
            .unwrap();
        (service, slots)
    }

    async fn assert_writes(&self, admitted: u64) {
        self.assert_allocations(admitted, 0).await;
    }

    async fn assert_allocations(&self, admitted: u64, agent_profiles: u64) {
        assert_eq!(
            self.db
                .collection::<Document>("agent_lifecycle_operations")
                .count_documents(doc! {})
                .await
                .unwrap(),
            admitted
        );
        for (collection, count) in [
            ("agent_profiles", agent_profiles),
            ("workspace_profiles", 0),
            ("sandbox_profiles", 0),
        ] {
            assert_eq!(
                self.db
                    .collection::<Document>(collection)
                    .count_documents(doc! {})
                    .await
                    .unwrap(),
                count
            );
        }
        assert_eq!(
            self.store
                .list_sandboxes(&self.owner.caller.subject, &Default::default())
                .await
                .unwrap()
                .items,
            vec![self.sandbox.clone()]
        );
        assert_eq!(
            self.store
                .list_workspaces(&self.sandbox.id, &Default::default())
                .await
                .unwrap()
                .items,
            vec![self.workspace.clone()]
        );
        assert!(self
            .store
            .list_worktrees(&self.workspace.id, &Default::default())
            .await
            .unwrap()
            .items
            .is_empty());
        assert!(self
            .store
            .list_agents(&self.owner.caller.subject, &Default::default())
            .await
            .unwrap()
            .items
            .is_empty());
    }

    fn request(
        &self,
        context: Option<&str>,
        mode: Option<&str>,
        message: bool,
    ) -> AgentLifecycleCreateRequest {
        let mut body = json!({"name":"New task"});
        if let Some(context) = context {
            body[context] = json!(if context == "workspace_id" {
                self.workspace.id.as_str()
            } else {
                self.sandbox.id.as_str()
            });
        }
        if let Some(mode) = mode {
            body["title_mode"] = json!(mode);
        }
        if message {
            body["initial_message"] = json!("Compare tools");
        }
        request(body)
    }
}

fn policies() -> [Option<Arc<TaskExperiencePolicy>>; 4] {
    [
        None,
        Some(Arc::new(TaskExperiencePolicy::default())),
        Some(Arc::new(serde_json::from_value(json!({
            "mode":"accounts", "accounts":["another-owner"], "capabilities":["task_home_admission"]
        })).unwrap())),
        Some(fixture::task_policy()),
    ]
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable local replica set"]
async fn explicit_title_modes_require_admission_policy_with_or_without_initial_message() {
    for context in [None, Some("workspace_id"), Some("sandbox_id")] {
        for (policy_index, policy) in policies().into_iter().enumerate() {
            let f = AdmissionFixture::new().await;
            let (service, _slots) = f.service(policy).await;
            let mut admitted = 0;
            for mode in [Some("automatic"), Some("named"), None] {
                for message in [false, true] {
                    let input = f.request(context, mode, message);
                    let key = format!("title-{mode:?}-message-{message}");
                    let result = service
                        .create(&f.owner.caller, Some(&f.owner), None, input.clone(), &key)
                        .await;
                    let allowed = policy_index == 3 || (mode.is_none() && !message);
                    if allowed {
                        let receipt = result.unwrap();
                        admitted += 1;
                        let record = f
                            .operations
                            .read_for_owner(&f.owner.caller.subject, &receipt.id)
                            .await
                            .unwrap()
                            .unwrap();
                        assert_eq!(
                            serde_json::to_value(&record.input.request).unwrap(),
                            serde_json::to_value(&input).unwrap()
                        );
                    } else {
                        assert!(matches!(result, Err(AgentLifecycleProvisioningError::Forbidden)),
                            "context={context:?} policy={policy_index} mode={mode:?} message={message}: {result:?}");
                        assert!(f
                            .operations
                            .replay(&f.owner.caller.subject, &key, &input)
                            .await
                            .unwrap()
                            .is_none());
                    }
                    f.assert_writes(admitted).await;
                }
            }
            f.db.drop().await.unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable local replica set"]
async fn admitted_title_modes_replay_exactly_after_policy_is_withdrawn() {
    for context in [None, Some("workspace_id"), Some("sandbox_id")] {
        for mode in ["automatic", "named"] {
            for message in [false, true] {
                let f = AdmissionFixture::new().await;
                let (service, _slots) = f.service(Some(fixture::task_policy())).await;
                let input = f.request(context, Some(mode), message);
                let receipt = service
                    .create(
                        &f.owner.caller,
                        Some(&f.owner),
                        None,
                        input.clone(),
                        "admitted",
                    )
                    .await
                    .unwrap();
                for policy in policies().into_iter().take(3) {
                    let (reopened, _reopened_slots) = f.service(policy).await;
                    let replayed = reopened
                        .create(
                            &f.owner.caller,
                            Some(&f.owner),
                            None,
                            input.clone(),
                            "admitted",
                        )
                        .await
                        .unwrap();
                    assert_eq!(replayed.id, receipt.id);
                    let record = f
                        .operations
                        .read_for_owner(&f.owner.caller.subject, &receipt.id)
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(
                        serde_json::to_value(&record.input.request).unwrap(),
                        serde_json::to_value(&input).unwrap()
                    );
                    let mut changed = input.clone();
                    changed.title_mode = None;
                    assert!(matches!(
                        reopened
                            .create(&f.owner.caller, Some(&f.owner), None, changed, "admitted")
                            .await,
                        Err(AgentLifecycleProvisioningError::Conflict(_))
                    ));
                    assert!(matches!(
                        reopened
                            .create(
                                &f.owner.caller,
                                Some(&f.owner),
                                None,
                                input.clone(),
                                "new-admission"
                            )
                            .await,
                        Err(AgentLifecycleProvisioningError::Forbidden)
                    ));
                    f.assert_writes(1).await;
                }
                f.db.drop().await.unwrap();
            }
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable local replica set"]
async fn contextual_private_profiles_replay_a_lost_agent_mark_with_the_full_title() {
    for context in ["workspace_id", "sandbox_id"] {
        for (title, profile, workspace_stem) in [
            ("测".repeat(27), "测".repeat(26), "测".repeat(23)),
            ("测".repeat(64), "测".repeat(26), "测".repeat(23)),
            ("🦀".repeat(64), "🦀".repeat(20), "🦀".repeat(17)),
            ("é".repeat(40), "é".repeat(40), "é".repeat(35)),
        ] {
            let f = AdmissionFixture::new().await;
            f.replay_contextual_name(context, &title, &profile, &workspace_stem, &title)
                .await;
            f.db.drop().await.unwrap();
        }
    }
}

impl AdmissionFixture {
    async fn wait_for_contextual_agent(&self, operation: &str) -> AgentId {
        loop {
            for mut child in self
                .store
                .list_workspaces(&self.sandbox.id, &Default::default())
                .await
                .unwrap()
                .items
            {
                if child.status == WorkspaceStatus::Preparing {
                    let revision = child.revision;
                    child.record_resolved_commit("a".repeat(40)).unwrap();
                    child
                        .transition(WorkspaceStatus::Ready, layer2_core::now_rfc3339(), None)
                        .unwrap();
                    self.store.save_workspace(revision, child).await.unwrap();
                }
            }
            let record = self
                .operations
                .read_for_owner(&self.owner.caller.subject, operation)
                .await
                .unwrap()
                .unwrap();
            if let Some(id) = record.agent_id {
                return AgentId(id);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn admit_contextual_name(&self, context: &str, title: &str) -> String {
        // Recreate a retained operation without running the new admission checks.
        let subject = &self.owner.caller.subject;
        let mut request = self.request(Some(context), None, false);
        request.name = title.into();
        let input = LifecycleInput {
            behavior: LifecycleBehavior::PromptRepository,
            managed_agent_instructions: None,
            setup_message: Some(validation::setup_message(&request)),
            request,
            resolved_image: None,
            capacity: Some(Default::default()),
            sandbox_availability: Default::default(),
            capabilities: vec![Capability::UseOwnSandboxes],
            actor: Some(self.owner.actor.clone()),
        };
        let CreateResult::Created(id) = self
            .operations
            .create(subject, "context-name", input)
            .await
            .unwrap()
        else {
            panic!("expected a new operation");
        };
        id
    }

    async fn replay_contextual_name(
        &self,
        context: &str,
        title: &str,
        expected: &str,
        workspace_stem: &str,
        stored_title: &str,
    ) {
        use layer2_core::profiles::{AgentProfileStore, WorkspaceProfileStore};
        use layer2_core::sandbox::AgentStatus;
        use mongodb::bson::DateTime;

        let subject = &self.owner.caller.subject;
        let (first, _slots) = self.service(None).await;
        let id = if title != stored_title {
            // Exercise a decorated name already admitted by the previous version.
            self.admit_contextual_name(context, title).await
        } else {
            let mut request = self.request(Some(context), None, false);
            request.name = title.into();
            first
                .create(
                    &self.owner.caller,
                    Some(&self.owner),
                    None,
                    request,
                    "context-name",
                )
                .await
                .unwrap()
                .id
        };
        let agent_id = tokio::select! {
            result = first.run_worker(&id) => panic!("worker exited before readiness: {result:?}"),
            result = tokio::time::timeout(Duration::from_secs(10), self.wait_for_contextual_agent(&id)) => result.unwrap(),
        };
        drop(first);
        let mut agent = self.store.get_agent(&agent_id).await.unwrap().unwrap();
        let expected_override = (title != stored_title).then_some(title);
        assert_eq!(agent.title.as_deref(), Some(stored_title));
        assert_eq!(
            agent.conversation.preferences.title.as_deref(),
            expected_override
        );
        assert_eq!(agent.conversation.preferences.revision, 0);
        if let Some(exact) = expected_override {
            let mongo = crate::store::MongoSandboxStore::open(self.db.client(), self.db.name())
                .await
                .unwrap();
            // Insert the revision-one aggregate before the Ready transition
            // below advances the in-memory copy to revision two.
            let mut initial = agent.clone();
            persist_ready_agent(&mongo, &mut initial).await;
            let reopened = crate::store::MongoSandboxStore::open(self.db.client(), self.db.name())
                .await
                .unwrap();
            let row = reopened.get_agent(&agent.id).await.unwrap().unwrap();
            assert_eq!(row.title.as_deref(), Some(stored_title));
            assert_eq!(row.conversation.preferences.title.as_deref(), Some(exact));
            assert_eq!(row.conversation.preferences.revision, 0);
            let projected = reopened.agent_title(&agent.id).await.unwrap().unwrap();
            assert_eq!(projected.title.as_str(), stored_title);
            assert_eq!(projected.source, AgentTitleSource::User);
        }
        let profile = self
            .profiles
            .agent_profile(&agent.profile.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(profile.name, expected);
        let workspace = self
            .store
            .get_workspace(&agent.workspace_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(workspace.sandbox_id, self.sandbox.id);
        if context == "sandbox_id" {
            assert_ne!(workspace.id, self.workspace.id);
            let stored = self
                .profiles
                .workspace_profile(&workspace.profile.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(stored.name, format!("{workspace_stem} workspace"));
        } else {
            assert_eq!(workspace.id, self.workspace.id);
        }

        // Restore the crash point after private profile and Agent admission
        // but before the worker recorded the Agent ID. Reclaim the expired lease.
        let update = self
            .db
            .collection::<Document>("agent_lifecycle_operations")
            .update_one(
                doc! {"_id": &id, "agent_id": agent_id.as_str()},
                doc! {"$set": {"agent_id": null, "lease_expires_at": DateTime::from_millis(0)}},
            )
            .await
            .unwrap();
        assert_eq!(update.matched_count, 1);
        let revision = agent.revision;
        agent.conversation.conversation_id = Some("original-conversation".into());
        agent.conversation.runtime_generation = Some(1);
        agent
            .transition(AgentStatus::Ready, layer2_core::now_rfc3339(), None)
            .unwrap();
        self.store
            .save_agent(revision, agent.clone())
            .await
            .unwrap();
        let profiles = Arc::new(
            crate::store::MongoProfileStore::open(self.db.client(), self.db.name())
                .await
                .unwrap(),
        );
        let restarted = fixture::facade(
            self.store.clone(),
            profiles.clone(),
            Arc::new(MongoAgentLifecycleStore::open(&self.db).await.unwrap()),
        );
        tokio::time::timeout(Duration::from_secs(10), restarted.run_worker(&id))
            .await
            .unwrap()
            .unwrap();
        let completed = self
            .operations
            .read_for_owner(subject, &id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(completed.status, "succeeded");
        assert_eq!(completed.agent_id.as_deref(), Some(agent_id.as_str()));
        assert_eq!(completed.input.request.name, title);
        let agents = self
            .store
            .list_agents(subject, &Default::default())
            .await
            .unwrap()
            .items;
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].id, agent_id);
        assert_eq!(agents[0].workspace_id, workspace.id);
        assert_eq!(agents[0].title.as_deref(), Some(stored_title));
        assert_eq!(
            agents[0].conversation.preferences,
            agent.conversation.preferences
        );
        assert_eq!(agents[0].profile, agent.profile);
        assert_eq!(
            profiles
                .agent_profile(&agent.profile.id)
                .await
                .unwrap()
                .unwrap(),
            profile
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable local replica set"]
async fn decorated_workspace_names_recover_after_admission_and_a_lost_agent_mark() {
    for (name, clean) in [
        ("【测试】", "测试"),
        ("(draft)", "draft"),
        ("\"a\"", "a"),
        ("★ a", "a"),
        ("# a", "a"),
    ] {
        let f = AdmissionFixture::new().await;
        f.replay_contextual_name("workspace_id", name, name, name, clean)
            .await;
        f.db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable local replica set"]
async fn empty_title_is_rejected_before_admission_and_an_old_retry_ends_with_its_sandbox() {
    use crate::agent_lifecycle::{read_operation, test_post};
    use axum::http::StatusCode;
    use layer2_core::sandbox::AgentServiceError;
    use mongodb::bson::DateTime;
    use serde_json::Value;

    let f = AdmissionFixture::new().await;
    let (service, _slots) = f.service(None).await;
    let app =
        fixture::creation_routes(&f.db, f.store.clone(), f.profiles.clone(), service.clone()).await;
    let key = "context-name";
    let mut body = String::new();
    for context in [None, Some("sandbox_id"), Some("workspace_id")] {
        let mut request = f.request(context, None, false);
        request.name = "★".into();
        body = serde_json::to_string(&request).unwrap();
        let (status, bytes) = test_post(app.clone(), key, &body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let problem: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(problem["code"], "invalid_request");
        assert!(problem["detail"]
            .as_str()
            .unwrap()
            .contains("decorative symbols"));
        f.assert_writes(0).await;
    }

    // Reproduce pre-upgrade custody using the old writer's error, real retry
    // updates and real claims. Advance only the due time between attempts.
    let id = f.admit_contextual_name("workspace_id", "★").await;
    let rows = f.db.collection::<Document>("agent_lifecycle_operations");
    for attempt in 1..=7 {
        let claimed = f.operations.claim(&id).await.unwrap().unwrap();
        let lease = claimed.lease().unwrap();
        assert_eq!(claimed.attempts, attempt);
        f.operations
            .mark_sandbox(&lease, f.sandbox.id.as_str())
            .await
            .unwrap();
        // The old Worker committed the private profile before the Agent insert.
        service
            .lifecycle_profiles(&f.owner.caller.subject, &lease)
            .create_agent_for_owner(
                &f.owner.caller.subject,
                &inline_profile_key(key, "agent"),
                claimed.input.request.name.clone(),
                "Inline Agent Manager configuration".into(),
                validation::agent_content_for(&Default::default(), claimed.input.behavior).unwrap(),
            )
            .await
            .unwrap();
        let old = AgentServiceError::Corrupt("agent title is not canonical".into());
        assert!(matches!(
            validation::agent_error(old),
            AgentLifecycleProvisioningError::Unavailable
        ));
        f.operations.retry(&lease, claimed.attempts).await.unwrap();
        if attempt == 1 {
            // A worker that no longer holds this lease cannot publish a refusal.
            assert!(f.operations.fail(&lease, "obsolete claim").await.is_err());
        }
        let queued = f
            .operations
            .read_for_owner(&f.owner.caller.subject, &id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(queued.status, "queued");
        assert_eq!(queued.sandbox_id.as_deref(), Some(f.sandbox.id.as_str()));
        assert!(queued.agent_id.is_none());
        assert_eq!(
            queued.retry_at.unwrap().timestamp_millis() - queued.updated_at.timestamp_millis(),
            [5000, 10000, 20000, 40000, 60000, 60000, 60000][(attempt - 1) as usize]
        );
        assert!(queued.terminal_receipt().unwrap().is_none());
        let due = rows
            .update_one(
                doc! {"_id": &id, "status": "queued"},
                doc! {"$set": {"retry_at": DateTime::from_millis(0)}},
            )
            .await
            .unwrap();
        assert_eq!(due.matched_count, 1);
    }
    f.assert_allocations(1, 1).await;
    let (status, pending) = test_post(app.clone(), key, &body).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(serde_json::from_slice::<Value>(&pending).unwrap()["id"], id);

    service.run_worker(&id).await.unwrap();
    let failed = f
        .operations
        .read_for_owner(&f.owner.caller.subject, &id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.attempts, 8);
    assert_eq!(failed.status, "failed");
    assert!(failed.retry_at.is_none());
    assert!(failed.agent_id.is_none());
    assert_eq!(failed.sandbox_id.as_deref(), Some(f.sandbox.id.as_str()));
    let reason = failed.error.as_deref().unwrap();
    assert!(reason.contains("decorative symbols"));
    assert!(reason.contains(f.sandbox.id.as_str()));
    assert_eq!(read_operation(&app, &id).await["error"], reason);
    let (status, receipt) = failed.terminal_receipt().unwrap().unwrap();
    assert_eq!(status, StatusCode::CONFLICT.as_u16());
    assert_eq!(
        serde_json::from_slice::<Value>(&receipt).unwrap()["error"],
        reason
    );
    for _ in 0..2 {
        assert_eq!(
            test_post(app.clone(), key, &body).await,
            (StatusCode::CONFLICT, receipt.clone())
        );
        assert!(f.operations.claim(&id).await.unwrap().is_none());
    }
    f.assert_allocations(1, 1).await;
    f.db.drop().await.unwrap();
}
