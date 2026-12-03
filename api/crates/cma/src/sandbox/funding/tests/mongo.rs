use super::super::mongo::MongoFundingStateStore;
use super::*;
use layer2_core::sandbox::store::{AgentStore as _, SandboxEventStore as _, SandboxStore as _};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentStatus, SandboxEvent, SandboxEventKind, SandboxStatus, Workspace,
};
use layer2_core::sandbox_usage_service::SandboxUsageStore as _;
use mongodb::bson::{doc, Document};
mod runtime_controls;

mod missing_tests;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn non_cohort_mongo_decision_survives_restart_and_is_not_due_for_funding() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_funding_cohort_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let source = Arc::new(MongoFundingStateStore(store));
    let fake = Harness::new();
    let sandbox = fake.sandbox.clone();
    let mut state = SandboxBillingState::new(&sandbox, 1);
    source.save(&mut state).await.unwrap();
    state.unbilled_generation = Some(1);
    source.save(&mut state).await.unwrap();
    assert!(source.due(500).await.unwrap().is_empty());
    let reopened = Arc::new(MongoFundingStateStore(Arc::new(
        MongoSandboxStore::open(&client, &name).await.unwrap(),
    )));
    assert_eq!(reopened.load(&sandbox.id).await.unwrap(), Some(state));
    let adapter =
        ProviderFundingAdapter::new(fake.provider.clone(), reopened, fake.control.clone());
    assert_eq!(
        adapter.ensure_coverage(&sandbox, at(500)).await.unwrap(),
        None
    );
    adapter.settle(&sandbox, at(501)).await.unwrap();
    assert_eq!(adapter.renew_due(at(800)).await.unwrap(), 0);
    assert_eq!(fake.provider.quotes.load(Ordering::SeqCst), 0);
    assert!(fake.provider.requests.lock().unwrap().is_empty());
    assert!(fake.control.pauses.lock().unwrap().is_empty());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn funding_mongo_cas_restart_retained_zero_evidence_and_due_recovery() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_funding_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let source = MongoFundingStateStore(store.clone());
    let mut sandbox = sandbox();
    sandbox.revision = 1;
    let start = layer2_core::seconds_from_rfc3339(&sandbox.created_at).unwrap();
    store.create_sandbox(sandbox.clone()).await.unwrap();
    store
        .append_sandbox_event(
            &sandbox.id,
            sandbox.created_at.clone(),
            SandboxEventKind::Created,
        )
        .await
        .unwrap();
    assert!(source.load(&sandbox.id).await.unwrap().is_none());
    assert_eq!(
        source.sandbox(&sandbox.id).await.unwrap().unwrap().id,
        sandbox.id
    );
    let mut state = SandboxBillingState::new(&sandbox, 1);
    let mut duplicate = state.clone();
    source.save(&mut state).await.unwrap();
    assert_eq!(state.revision, 1);
    assert_eq!(
        source.save(&mut duplicate).await,
        Err(FundingError::Conflict)
    );
    let mut stale = state.clone();
    state.retry_at = start + 20;
    source.save(&mut state).await.unwrap();
    assert_eq!(source.save(&mut stale).await, Err(FundingError::Conflict));
    assert!(source.due(start + 19).await.unwrap().is_empty());
    assert_eq!(source.due(start + 20).await.unwrap().len(), 1);
    let reopened = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let recovered = MongoFundingStateStore(reopened.clone());
    assert_eq!(recovered.load(&sandbox.id).await.unwrap(), Some(state));
    source
        .checkpoint(&sandbox.id, at(start + 60))
        .await
        .unwrap();
    let before = source.events(&sandbox.id, 0).await.unwrap();
    assert_eq!(before.len(), 2);
    assert_eq!(before[1].quantity.uptime_seconds, 60);
    sandbox.runtime = None;
    sandbox.lifecycle.home.as_mut().unwrap().released = true;
    sandbox.status = SandboxStatus::Retired;
    sandbox.retired_at = Some(layer2_core::rfc3339_at(at(start + 60)));
    sandbox.purge_after = Some(layer2_core::rfc3339_at(at(start + 3600)));
    sandbox.updated_at = layer2_core::rfc3339_at(at(start + 60));
    let revision = sandbox.revision;
    sandbox.revision += 1;
    store.save_sandbox(revision, sandbox.clone()).await.unwrap();
    let (a, b) = tokio::join!(
        source.checkpoint(&sandbox.id, at(start + 300)),
        recovered.checkpoint(&sandbox.id, at(start + 300))
    );
    a.unwrap();
    b.unwrap();
    let usage = reopened.usage(&sandbox.id).await.unwrap().unwrap();
    assert_eq!(usage.last_observed_at, start + 300);
    assert_eq!(usage.totals.uptime_seconds, 60);
    let evidence = recovered.events(&sandbox.id, 2).await.unwrap();
    assert_eq!(evidence.len(), 2);
    assert_eq!(evidence[1].allocation, Allocation::default());
    assert_eq!(
        evidence[1].quantity,
        layer2_core::sandbox_usage::UsageTotals::default()
    );
    let missing = SandboxId("sbx_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into());
    assert!(source.sandbox(&missing).await.unwrap().is_none());
    source.checkpoint(&missing, at(start + 300)).await.unwrap();
    let (adapter, _) = layer3_adapter::codex::CodexAdapter::in_memory(Default::default());
    let adapter: Arc<dyn layer3_adapter::SandboxAdapter> = Arc::new(adapter);
    let control = super::super::mongo::RuntimeControl {
        store: store.clone(),
        adapter: adapter.clone(),
        deployment: "fixture".into(),
    };
    control
        .deadline(deadline(&sandbox, start + 400))
        .await
        .unwrap(); // no runtime needs no provider mutation
    control
        .pause(target(&sandbox), "unfunded", at(start + 300))
        .await
        .unwrap(); // retired is not eligible
    store.install_sandbox_admission_routing_fixture().unwrap();
    let (active, agents) = store.seed_prepaid_pause_fixture().await;
    assert!(matches!(
        control.deadline(deadline(&active, start + 400)).await,
        Err(FundingError::Retryable(_))
    ));
    control
        .pause(target(&active), "producer HTTP 402", at(start + 300))
        .await
        .unwrap();
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap().unwrap().status,
        SandboxStatus::Pausing
    );
    let row = client
        .database(&name)
        .collection::<Document>("sandboxes")
        .find_one(doc! { "_id": active.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("op_pause_cause").unwrap(), "prepaid_funding");
    assert!(agents
        .iter()
        .any(|agent| agent.status == AgentStatus::Working));
    for agent in agents {
        let parked = store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(parked.status, AgentStatus::Paused);
        assert_eq!(parked.revision, agent.revision + 1);
        assert_eq!(
            parked.conversation.last_seq,
            agent.conversation.last_seq + 1
        );
    }
    let disabled = production(None, store.clone(), adapter.clone(), "test".into()).unwrap();
    assert_eq!(
        disabled.ensure_coverage(&active, at(start)).await.unwrap(),
        None
    );
    production(
        Some(SandboxBillingConfig {
            base_url: "https://nyx.example/api/v1/billing/sandboxes/"
                .parse()
                .unwrap(),
            credential_ref: "NYX_TEST_SECRET_REFERENCE".into(),
            client_credentials: None,
            producer_id: uuid::Uuid::new_v4().to_string(),
        }),
        store,
        adapter,
        "test".into(),
    )
    .unwrap();
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepaid_funding_pause_requires_complete_pinned_roster() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::{AgentLogKind, AgentOrigin};

    // Missing slot. A manual Ready Agent on the pinned revision supplies
    // activity evidence in the same Workspace but never fills the slot.
    let missing = PinnedRoster::seed(false).await;
    let observed = missing.sandbox().await;
    assert_eq!(observed.status, SandboxStatus::Active);
    assert!(observed.pause_eligibility().is_ok());
    let pins = &missing.workspace.profile.content.agent_profiles;
    assert_eq!(pins.len(), 1);
    let manual = &missing.agents[0];
    assert_eq!(manual.status, AgentStatus::Ready);
    assert_eq!(manual.workspace_id, missing.workspace.id);
    assert_eq!(manual.profile.id, pins[0].id);
    assert_eq!(manual.profile.revision, pins[0].revision);
    for agent in &missing.agents {
        assert_eq!(agent.origin, AgentOrigin::Manual);
    }
    let before = missing.majority_rows().await;
    assert_eq!(before.workspaces.len(), 1);
    assert_eq!(before.agents.len(), missing.agents.len());
    assert!(!before.agent_log.is_empty());
    assert!(before.events.is_empty());
    assert!(before.sandbox[0].get_str("op_pause_cause").is_err());
    // The roster's store Conflict reaches the funding caller as Conflict.
    let refused = missing.pause(&observed).await;
    assert_eq!(refused, Err(FundingError::Conflict));
    // Majority readback: no Pause receipt, in-flight Pause or parked Agent.
    assert_eq!(missing.majority_rows().await, before);
    let parent = missing.sandbox().await;
    assert_eq!(parent, observed);
    assert!(parent.in_flight_operation().is_none());
    assert!(parent.lifecycle.paused_notice.is_none());
    for agent in &missing.agents {
        let current = missing.agent(agent).await;
        assert_eq!(current.status, agent.status);
        assert_eq!(current.revision, agent.revision);
        let log = missing.log(agent).await;
        assert_eq!(log.len() as u64, agent.conversation.last_seq);
    }
    missing.close().await;

    // Complete slot. The matching Agent has the same Workspace, the exact
    // pinned revision, the profile origin and the deterministic slot key.
    let complete = PinnedRoster::seed(true).await;
    let observed = complete.sandbox().await;
    assert_eq!(observed.status, SandboxStatus::Active);
    assert!(observed.pause_eligibility().is_ok());
    let pins = &complete.workspace.profile.content.agent_profiles;
    let slot = complete.agents.last().unwrap().clone();
    let key = format!("workspace-profile:{}:0", complete.workspace.id);
    let origin = AgentOrigin::WorkspaceProfile { index: 0 };
    assert_eq!(slot.creation_key, key);
    assert_eq!(slot.origin, origin);
    assert_eq!(slot.workspace_id, complete.workspace.id);
    assert_eq!(slot.profile.id, pins[0].id);
    assert_eq!(slot.profile.revision, pins[0].revision);
    assert_eq!(slot.status, AgentStatus::Ready);
    assert!(slot.work.is_settled());
    let before = complete.majority_rows().await;
    complete.pause(&observed).await.unwrap();
    let pausing = complete.sandbox().await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert_eq!(pausing.revision, observed.revision + 1);
    let notice = pausing.lifecycle.paused_notice.as_deref();
    let expected = "Prepaid funding unavailable: producer HTTP 402";
    assert_eq!(notice, Some(expected));
    let lease = pausing.in_flight_operation().unwrap().clone();
    assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    let fence = observed.operation_lease().map(|held| held.op_fence);
    assert_eq!(lease.op_fence, fence.unwrap_or(0) + 1);
    let id = observed.id.as_str();
    let tree = layer2_core::DeterministicKeyTree::new(id, "lifecycle", observed.revision);
    let operation_id = tree.supervisor_operation_key("pause.admit");
    assert_eq!(lease.op_id, operation_id.as_str());
    let rows = complete.majority_rows().await;
    assert_eq!(rows.workspaces, before.workspaces);
    assert_eq!(rows.agents.len(), complete.agents.len());
    let row = &rows.sandbox[0];
    assert_eq!(row.get_str("op_pause_cause").unwrap(), "prepaid_funding");
    let stored = row.get_document("op_lease").unwrap().clone();
    let stored: ActiveOpLease = mongodb::bson::deserialize_from_document(stored).unwrap();
    assert_eq!(stored, lease);
    assert_eq!(rows.events.len(), 1);
    let receipt = rows.events[0].get_str("lifecycle_command_receipt");
    assert!(receipt.is_ok());
    let events = complete.events().await;
    assert_eq!(events.len(), 1);
    let paused = SandboxEventKind::StatusChanged {
        from: SandboxStatus::Active,
        to: SandboxStatus::Pausing,
    };
    assert_eq!(events[0].kind, paused);
    for agent in &complete.agents {
        let parked = complete.agent(agent).await;
        assert_eq!(parked.status, AgentStatus::Paused);
        assert_eq!(parked.revision, agent.revision + 1);
        let seq = agent.conversation.last_seq + 1;
        assert_eq!(parked.conversation.last_seq, seq);
        let child = parked.operation_lease().unwrap();
        assert_eq!(child.op_id, lease.op_id);
        assert_eq!(child.op_kind, MajorOpKind::PauseSandbox);
        assert!(child.op_fence > agent.operation_fence());
    }
    let log = complete.log(&slot).await;
    assert_eq!(log.len() as u64, slot.conversation.last_seq + 1);
    assert!(matches!(
        log.last().unwrap().kind,
        AgentLogKind::StatusChanged {
            from: AgentStatus::Ready,
            to: AgentStatus::Paused,
        }
    ));
    complete.close().await;
}

fn target(sandbox: &Sandbox) -> FundingRuntime<'_> {
    FundingRuntime::for_state(
        &SandboxBillingState::new(sandbox, generation(sandbox)),
        sandbox,
    )
    .unwrap()
    .unwrap()
}

fn deadline(sandbox: &Sandbox, until: u64) -> FundedRuntime<'_> {
    target(sandbox)
        .confirmed(&FundingWindow {
            request_id: "fixture-request".into(),
            quote_id: "fixture-quote".into(),
            window_id: "fixture-window".into(),
            owner_id: sandbox.owner.to_string(),
            sandbox_id: sandbox.id.to_string(),
            runtime_generation: generation(sandbox),
            allocation: maximum_allocation(sandbox),
            covered_from: until - 300,
            covered_until: until,
            receipt: serde_json::json!({}),
        })
        .unwrap()
}

/// A prepaid Pause fixture in its own database whose Ready Workspace pins one Agent revision.
struct PinnedRoster {
    client: mongodb::Client,
    name: String,
    store: Arc<MongoSandboxStore>,
    reader: MongoSandboxStore,
    workspace: Workspace,
    agents: Vec<Agent>,
}

/// Majority rows that a Pause admission can touch.
#[derive(Debug, PartialEq)]
struct RosterRows {
    sandbox: Vec<Document>,
    workspaces: Vec<Document>,
    agents: Vec<Document>,
    agent_log: Vec<Document>,
    events: Vec<Document>,
}

impl PinnedRoster {
    /// `filled` adds the deterministic slot Agent for the pinned revision.
    async fn seed(filled: bool) -> Self {
        use crate::store::agent_access_fixtures;
        use layer2_core::ids::{AgentId, WorktreeId};
        use layer2_core::profiles::{content_digest, AgentProfileRef};
        use layer2_core::sandbox::store::WorkspaceStore as _;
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
    async fn pause(&self, observed: &Sandbox) -> Result<(), FundingError> {
        let (adapter, _) = layer3_adapter::codex::CodexAdapter::in_memory(Default::default());
        let control = super::super::mongo::RuntimeControl {
            store: self.store.clone(),
            adapter: Arc::new(adapter),
            deployment: "fixture".into(),
        };
        let start = layer2_core::seconds_from_rfc3339(&observed.updated_at).unwrap();
        control
            .pause(target(observed), "producer HTTP 402", at(start + 300))
            .await
    }

    async fn sandbox(&self) -> Sandbox {
        let id = &self.workspace.sandbox_id;
        self.reader.get_sandbox(id).await.unwrap().unwrap()
    }

    async fn agent(&self, agent: &Agent) -> Agent {
        let id = &agent.id;
        self.reader.get_agent(id).await.unwrap().unwrap()
    }

    async fn log(&self, agent: &Agent) -> Vec<AgentLogEntry> {
        use layer2_core::sandbox::store::AgentLogStore as _;
        let id = &agent.id;
        self.reader.agent_log(id, 0, 10).await.unwrap()
    }

    async fn events(&self) -> Vec<SandboxEvent> {
        let id = &self.workspace.sandbox_id;
        self.reader.sandbox_events(id, 0, 10).await.unwrap()
    }

    async fn majority_rows(&self) -> RosterRows {
        let id = self.workspace.sandbox_id.as_str();
        let ids = self.agents.iter().map(|agent| agent.id.as_str());
        let agents: Vec<_> = ids.collect();
        let parent = doc! {"_id": id};
        let child = doc! {"sandbox_id": id};
        let logs = doc! {"agent_id": {"$in": agents}};
        RosterRows {
            sandbox: self.rows("sandboxes", parent).await,
            workspaces: self.rows("workspaces", child.clone()).await,
            agents: self.rows("agents", child.clone()).await,
            agent_log: self.rows("agent_log", logs).await,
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

    async fn close(self) {
        let database = self.client.database(&self.name);
        database.drop().await.unwrap();
    }
}
