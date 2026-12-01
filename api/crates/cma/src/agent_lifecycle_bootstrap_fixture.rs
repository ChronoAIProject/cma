use super::*;
use layer2_core::sandbox::store::{AgentStore, InMemorySandboxStore};
use layer2_core::sandbox::{FixedSandboxCredentialPrerequisite, Sandbox, SandboxPolicy};
use tokio::sync::OwnedSemaphorePermit;

use super::super::fixture as existing;

pub(super) struct Fixture {
    pub db: mongodb::Database,
    pub client: mongodb::Client,
    pub store: Arc<InMemorySandboxStore>,
    pub operations: Arc<MongoAgentLifecycleStore>,
    pub service: Arc<InlineAgentLifecycle>,
    pub owner: CallerContext,
    pub record: crate::store::LifecycleRecord,
    pub sandbox: Sandbox,
    pub workspace_profile: WorkspaceProfileRef,
    _slots: OwnedSemaphorePermit,
}

impl Fixture {
    pub async fn new() -> Self {
        Self::with_request(request(
            json!({"name":"Early Agent", "profile":{"model":"model"}}),
        ))
        .await
    }

    pub async fn with_request(request: AgentLifecycleCreateRequest) -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("disposable local Mongo URI is required");
        assert!(
            uri.starts_with("mongodb://127.0.0.1:") || uri.starts_with("mongodb://localhost:"),
            "bootstrap orchestration tests require local disposable Mongo"
        );
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let db = client.database(&format!(
            "cma_bootstrap_lifecycle_test_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let operations = Arc::new(MongoAgentLifecycleStore::open(&db).await.unwrap());
        let profiles = Arc::new(
            crate::store::MongoProfileStore::open(&client, db.name())
                .await
                .unwrap(),
        );
        let store = Arc::new(InMemorySandboxStore::default());
        let service = existing::facade_with_limit(
            store.clone(),
            profiles,
            operations.clone(),
            SandboxPolicy::default().max_sandboxes_per_owner,
            FixedSandboxCredentialPrerequisite::Ready,
        );
        let service = if request.initial_message.is_some() {
            service.with_task_experience(existing::task_policy())
        } else {
            service
        };
        let slots = service
            .worker_slots
            .clone()
            .acquire_many_owned(crate::store::DISCOVERY_BATCH as u32)
            .await
            .unwrap();
        let mut owner = existing::context("owner");
        owner.caller.authorization =
            Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
        let receipt = service
            .create(&owner.caller, Some(&owner), None, request, "early-request")
            .await
            .unwrap();
        let record = operations.claim(&receipt.id).await.unwrap().unwrap();
        assert!(record.input.sandbox_availability.always_keep_alive);
        let (_, workspace_profile, sandbox_profile) = profiles::create_profiles(
            service.profiles.as_ref(),
            &owner.caller,
            &guidance::provisioning_request(
                &record.input.request,
                record.input.managed_agent_instructions.as_deref(),
            ),
            None,
            &record.key,
            record.input.captured_capacity(service.bounds),
            record.input.captured_limits(),
            record.input.behavior,
            record.input.sandbox_availability,
            "",
        )
        .await
        .unwrap();
        let lease = record.lease().unwrap();
        let sandbox = admission::create_sandbox_with_fence(
            service.sandbox.as_ref(),
            &owner.caller,
            sandbox_profile,
            &record.input.request.name,
            &lease,
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(sandbox.status, SandboxStatus::Provisioning);
        assert_eq!(sandbox.limits, record.input.captured_limits());
        operations
            .mark_sandbox(&lease, sandbox.id.as_str())
            .await
            .unwrap();
        let record = operations
            .read_for_owner(&owner.caller.subject, &record.id)
            .await
            .unwrap()
            .unwrap();
        Self {
            db,
            client,
            store,
            operations,
            service,
            owner,
            record,
            sandbox,
            workspace_profile,
            _slots: slots,
        }
    }

    pub async fn record(&self) -> crate::store::LifecycleRecord {
        self.operations
            .read_for_owner(&self.owner.caller.subject, &self.record.id)
            .await
            .unwrap()
            .unwrap()
    }

    pub async fn published(&self) -> (crate::store::LifecycleRecord, Agent, Workspace) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let record = self.record().await;
                if let Some(id) = &record.agent_id {
                    let agent = self
                        .store
                        .get_agent(&AgentId(id.clone()))
                        .await
                        .unwrap()
                        .unwrap();
                    let workspace = self
                        .store
                        .get_workspace(&agent.workspace_id)
                        .await
                        .unwrap()
                        .unwrap();
                    return (record, agent, workspace);
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("facade did not publish Agent before runtime readiness")
    }

    pub async fn restart(&self) -> Arc<InlineAgentLifecycle> {
        existing::facade(
            self.store.clone(),
            Arc::new(
                crate::store::MongoProfileStore::open(&self.client, self.db.name())
                    .await
                    .unwrap(),
            ),
            Arc::new(MongoAgentLifecycleStore::open(&self.db).await.unwrap()),
        )
    }
}

pub(super) fn work(record: &crate::store::LifecycleRecord) -> ProvisionInput {
    ProvisionInput {
        creation_fence: None,
        behavior: record.input.behavior,
        first_message: validation::admitted_first_message(&record.input),
        request: guidance::provisioning_request(
            &record.input.request,
            record.input.managed_agent_instructions.as_deref(),
        ),
        runtime_image: record.input.resolved_image.clone(),
        capacity: record.input.capacity.unwrap(),
        limits: record.input.captured_limits(),
        sandbox_availability: record.input.sandbox_availability,
        key: record.key.clone(),
        lease: record.lease().unwrap(),
        existing_sandbox_id: record.sandbox_id.clone(),
        existing_agent_id: record.agent_id.clone(),
        actor: record.input.actor.clone(),
        canary_profiles: None,
        repository_access_pin: None,
    }
}

pub(super) async fn publish_ready_agent(
    store: &InMemorySandboxStore,
    mut agent: Agent,
    at: String,
) {
    assert_eq!(agent.status, AgentStatus::Starting);
    assert!(agent.has_no_runtime_effects());
    assert!(agent.work.lease.is_none());
    let mut settled = crate::auth::test_resources::agent(
        agent.id.as_str(),
        agent.worktree_id.as_str(),
        agent.workspace_id.as_str(),
        agent.sandbox_id.as_str(),
        agent.owner.as_str(),
        AgentStatus::Ready,
    )
    .work;
    settled.next_fence = agent.work.next_fence;
    settled.ready_at.clone_from(&agent.work.ready_at);
    agent.work = settled;
    agent.conversation.conversation_id = Some("original-conversation".into());
    agent.conversation.runtime_generation = Some(1);
    let revision = agent.revision;
    agent.transition(AgentStatus::Ready, at, None).unwrap();
    store.save_agent(revision, agent).await.unwrap();
}
