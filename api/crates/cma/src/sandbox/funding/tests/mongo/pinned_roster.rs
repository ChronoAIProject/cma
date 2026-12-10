//! A prepaid funding Pause fixture whose Ready Workspace pins one exact
//! Agent Profile revision, with every row a Pause admission can touch.
use super::*;

/// A prepaid Pause fixture in its own database whose Ready Workspace pins one Agent revision.
pub(super) struct PinnedRoster {
    pub(super) client: mongodb::Client,
    pub(super) name: String,
    pub(super) store: Arc<MongoSandboxStore>,
    pub(super) reader: MongoSandboxStore,
    pub(super) workspace: Workspace,
    pub(super) agents: Vec<Agent>,
}

/// The Ready Worktree `agent` works in.
fn worktree(workspace: &Workspace, agent: &Agent) -> layer2_core::sandbox::Worktree {
    layer2_core::sandbox::Worktree {
        id: agent.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: workspace.sandbox_id.clone(),
        owner: workspace.owner.clone(),
        name: agent.id.to_string(),
        path: format!("{}/.worktrees/{}", workspace.path, agent.id),
        branch: format!("cma/{}", agent.id),
        base_commit: "a".repeat(40),
        status: layer2_core::sandbox::WorktreeStatus::Ready,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    }
}

/// Majority rows that a Pause admission can touch.
#[derive(Debug, PartialEq)]
pub(super) struct RosterRows {
    pub(super) sandbox: Vec<Document>,
    pub(super) workspaces: Vec<Document>,
    pub(super) agents: Vec<Document>,
    pub(super) agent_log: Vec<Document>,
    pub(super) worktrees: Vec<Document>,
    pub(super) lifecycle_operations: Vec<Document>,
    pub(super) events: Vec<Document>,
}

impl PinnedRoster {
    /// `filled` adds the deterministic slot Agent for the pinned revision.
    pub(super) async fn seed(filled: bool) -> Self {
        use crate::store::agent_access_fixtures;
        use layer2_core::ids::{AgentId, WorktreeId};
        use layer2_core::profiles::{content_digest, AgentProfileRef};
        use layer2_core::sandbox::store::{WorkspaceStore as _, WorktreeStore as _};
        use layer2_core::sandbox::AgentOrigin;
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let name = format!("cma_funding_roster_{}", uuid::Uuid::new_v4().simple());
        let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        store.install_sandbox_admission_routing_fixture().unwrap();
        let (parent, mut agents) = store.seed_prepaid_pause_fixture().await;
        let manual = agents[0].clone();
        let mut workspace = agent_access_fixtures::workspace(&parent, "prepaid-funding");
        workspace.id = manual.workspace_id.clone();
        let pin = AgentProfileRef::new(manual.profile.id.clone(), manual.profile.revision);
        workspace.profile.content.agent_profiles.push(pin);
        workspace.profile.digest = content_digest(&workspace.profile.content).unwrap();
        store.create_workspace(workspace.clone()).await.unwrap();
        if filled {
            let mut slot = manual;
            slot.id = AgentId("agt_prepaid_funding_slot".into());
            slot.worktree_id = WorktreeId("wkt_prepaid_funding_slot".into());
            slot.creation_key = format!("workspace-profile:{}:0", workspace.id);
            slot.origin = AgentOrigin::WorkspaceProfile { index: 0 };
            slot.conversation.conversation_id = Some("conversation-prepaid-slot".into());
            store
                .insert_retained_history_fixture(&mut slot, &parent.updated_at)
                .await;
            agents.push(slot);
        }
        // Each Agent owns its Ready Worktree, so the snapshot carries them.
        for agent in &agents {
            store
                .create_worktree(worktree(&workspace, agent))
                .await
                .unwrap();
        }
        let reader = MongoSandboxStore::open(&client, &name).await.unwrap();
        Self {
            client,
            name,
            store,
            reader,
            workspace,
            agents,
        }
    }

    /// The production trigger with the observed revision and a synthetic producer 402.
    pub(super) async fn pause(&self, observed: &Sandbox) -> Result<(), FundingError> {
        let (adapter, _) = layer3_adapter::codex::CodexAdapter::in_memory(Default::default());
        let control = crate::sandbox::funding::mongo::RuntimeControl {
            store: self.store.clone(),
            adapter: Arc::new(adapter),
            deployment: "fixture".into(),
        };
        let start = layer2_core::seconds_from_rfc3339(&observed.updated_at).unwrap();
        control
            .pause(target(observed), "producer HTTP 402", at(start + 300))
            .await
    }

    pub(super) async fn sandbox(&self) -> Sandbox {
        let id = &self.workspace.sandbox_id;
        self.reader.get_sandbox(id).await.unwrap().unwrap()
    }

    pub(super) async fn agent(&self, agent: &Agent) -> Agent {
        let id = &agent.id;
        self.reader.get_agent(id).await.unwrap().unwrap()
    }

    pub(super) async fn log(&self, agent: &Agent) -> Vec<AgentLogEntry> {
        use layer2_core::sandbox::store::AgentLogStore as _;
        let id = &agent.id;
        self.reader.agent_log(id, 0, 10).await.unwrap()
    }

    pub(super) async fn events(&self) -> Vec<SandboxEvent> {
        let id = &self.workspace.sandbox_id;
        self.reader.sandbox_events(id, 0, 10).await.unwrap()
    }

    pub(super) async fn majority_rows(&self) -> RosterRows {
        let id = self.workspace.sandbox_id.as_str();
        let ids = self.agents.iter().map(|agent| agent.id.as_str());
        let agents: Vec<_> = ids.collect();
        let parent = doc! {"_id": id};
        let child = doc! {"sandbox_id": id};
        let logs = doc! {"agent_id": {"$in": agents}};
        // The store's agent lifecycle operation collection.
        let operations = "agent_lifecycle_operations";
        let operation = doc! {"$or": [{"sandbox_id": id}, {"record.sandbox_id": id}]};
        RosterRows {
            sandbox: self.rows("sandboxes", parent).await,
            workspaces: self.rows("workspaces", child.clone()).await,
            agents: self.rows("agents", child.clone()).await,
            agent_log: self.rows("agent_log", logs).await,
            worktrees: self.rows("worktrees", child.clone()).await,
            lifecycle_operations: self.rows(operations, operation).await,
            events: self.rows("sandbox_events", child).await,
        }
    }

    async fn rows(&self, collection: &str, filter: Document) -> Vec<Document> {
        use cma_am_mongo_primitives::majority_collection;
        use futures_util::TryStreamExt as _;
        let database = self.client.database(&self.name);
        let majority = majority_collection::<Document>(&database, collection);
        majority
            .find(filter)
            .sort(doc! {"_id": 1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap()
    }

    pub(super) async fn close(self) {
        let database = self.client.database(&self.name);
        database.drop().await.unwrap();
    }
}
