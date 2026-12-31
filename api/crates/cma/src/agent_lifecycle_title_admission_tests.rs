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
        assert_eq!(
            self.db
                .collection::<Document>("agent_lifecycle_operations")
                .count_documents(doc! {})
                .await
                .unwrap(),
            admitted
        );
        for collection in ["agent_profiles", "workspace_profiles", "sandbox_profiles"] {
            assert_eq!(
                self.db
                    .collection::<Document>(collection)
                    .count_documents(doc! {})
                    .await
                    .unwrap(),
                0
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
            f.replay_contextual_name(context, &title, &profile, &workspace_stem)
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

    async fn replay_contextual_name(
        &self,
        context: &str,
        title: &str,
        expected: &str,
        workspace_stem: &str,
    ) {
        use layer2_core::profiles::{AgentProfileStore, WorkspaceProfileStore};
        use layer2_core::sandbox::AgentStatus;
        use mongodb::bson::DateTime;

        // Store an already admitted request so an older worker must handle
        // the complete title even before its own admission limit is widened.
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
        let (first, _slots) = self.service(None).await;
        let agent_id = tokio::select! {
            result = first.run_worker(&id) => panic!("worker exited before readiness: {result:?}"),
            result = tokio::time::timeout(Duration::from_secs(10), self.wait_for_contextual_agent(&id)) => result.unwrap(),
        };
        drop(first);
        let mut agent = self.store.get_agent(&agent_id).await.unwrap().unwrap();
        assert_eq!(agent.title.as_deref(), Some(title));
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
        assert_eq!(agents[0].title.as_deref(), Some(title));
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
