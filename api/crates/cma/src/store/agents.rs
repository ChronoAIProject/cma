//! The Agent store port over the Core Store row codec.

use cma_core_store::sandbox_storage::agent_records::{
    self,
    rules::{agent_create, AgentCreateRefusal},
    AgentRowRepairs,
};
use cma_core_store::sandbox_storage::agent_save::OwnerScope;
use cma_core_store::sandbox_transactions::ApplyError;
use layer2_core::ids::{AgentId, SubjectId};
use layer2_core::sandbox::store::{
    AgentStore, Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};
use mongodb::Collection;

use super::agent_ownership::{
    admission::{store_deadline, AdmittedOpenError},
    FenceError,
};
use super::sandbox_mongo::MongoSandboxStore;

pub(super) use cma_core_store::create_rollback::{startup_operation_id, STARTUP_UNCLAIMED};
pub(super) use cma_core_store::sandbox_storage::agent_operation::revive_child_lease;
pub(super) use cma_core_store::sandbox_storage::agent_records::{
    agent_document, agent_replacement_fields, insert_startup_lease, LIVE_STATUSES,
};

/// Both repairs still have their owners in this crate.
const REPAIRS: AgentRowRepairs = AgentRowRepairs {
    bind_first_message: super::trigger_first_messages::hydrate,
    settle_purged_first_message:
        super::agent_log_segments::startup_failure::hydrate_purged_first_message,
};

pub(super) fn read_agent(document: &Document) -> Result<Agent, SandboxStoreError> {
    agent_records::read_agent(document, REPAIRS)
}

/// The ownership of this process, which Core Store has no access to.
fn owner_scope<'a>(
    store: &'a MongoSandboxStore,
    agent: &AgentId,
) -> OwnerScope<'a, MongoSandboxStore> {
    OwnerScope {
        store,
        scoped: store.agent_ownership.is_some()
            && layer2_core::agent_ownership::execution_owner().is_some(),
        member: store.admitted_owner_member(agent),
        open: |store, member| {
            Box::pin(async move {
                let opened = store.open_admitted_session(member, store_deadline(), "agent_save");
                opened.await.map_err(|error| match error {
                    AdmittedOpenError::Driver(error) => ApplyError::Driver(error),
                    timeout => ApplyError::Domain(timeout.into_store()),
                })
            })
        },
        fence: |store, agent, session| {
            Box::pin(async move {
                let fenced = store.fence_agent_effect_transaction(agent, session);
                fenced.await.map_err(|error| match error {
                    FenceError::Domain(error) => ApplyError::Domain(error),
                    FenceError::Driver(error) => ApplyError::Driver(error),
                })
            })
        },
    }
}

pub(super) fn validate_agent_record(
    document: &Document,
    agent: Agent,
) -> Result<Agent, SandboxStoreError> {
    agent_records::validate_agent_record(document, agent, REPAIRS)
}

pub(super) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(collection, agent_records::agent_indexes())
        .await
        .map(|_| ())
        .map_err(|error| layer2_core::StoreError::Unavailable(format!("agent indexes: {error}")))
}

#[async_trait::async_trait]
impl AgentStore for MongoSandboxStore {
    async fn trigger_ready_for_claim(
        &self,
        command: &layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    ) -> Result<(), SandboxStoreError> {
        super::trigger_first_messages::ready_for_claim(self, command).await
    }

    async fn trigger_execution_proof(
        &self,
        command: &layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    ) -> Result<layer2_core::sandbox::agent_io::TriggerExecutionProof, SandboxStoreError> {
        super::trigger_first_messages::proof(self, command).await
    }
    async fn require_legacy_first_message(&self, agent: &Agent) -> Result<(), SandboxStoreError> {
        super::trigger_first_messages::legacy(self, agent).await
    }

    async fn create_agent(&self, agent: Agent) -> Result<(), SandboxStoreError> {
        agent_create(
            agent.revision,
            agent.work.resolved_skills.is_some() || !agent.work.live_skills.is_empty(),
            agent.conversation.last_seq,
        )
        .map_err(|refusal| match refusal {
            AgentCreateRefusal::Conflict => SandboxStoreError::Conflict,
            AgentCreateRefusal::Sequence => SandboxStoreError::SequenceConflict,
        })?;
        // Creation provenance survives physical Sandbox purge. Its unique Agent
        // identity also fences recreation through this lower-level creation port.
        if self
            .agent_creation_provenance
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .map_err(|_| SandboxStoreError::Unavailable("Agent identity check unavailable".into()))?
            .is_some()
        {
            return Err(SandboxStoreError::Duplicate);
        }
        self.core()
            .insert_retirement_child(
                &self.agents,
                &agent.sandbox_id,
                agent_document(&agent)?,
                super::work_schema::query,
            )
            .await
    }

    async fn get_agent(&self, id: &AgentId) -> Result<Option<Agent>, SandboxStoreError> {
        let agent = self
            .agents
            .find_one(doc! { "_id": id.as_str() })
            .await
            .map_err(super::mongo_request_unavailable)?
            .as_ref()
            .map(read_agent)
            .transpose()?;
        if let Some(agent) = &agent {
            layer2_core::agent_ownership::receiver_diagnostics::observe_agent_sandbox(
                &agent.id,
                &agent.sandbox_id,
            );
        }
        Ok(agent)
    }

    async fn save_agent(
        &self,
        expected_revision: u64,
        agent: Agent,
    ) -> Result<(), SandboxStoreError> {
        let owner = owner_scope(self, &agent.id);
        self.core()
            .save_agent(expected_revision, &agent, REPAIRS, owner)
            .await
    }

    async fn list_agents(
        &self,
        owner: &SubjectId,
        page: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let mut filter = doc! { "owner": owner.as_str() };
        if let Some(cursor) = &page.cursor {
            filter.insert("_id", doc! { "$gt": cursor });
        }
        let mut read = super::mongo_read_telemetry::Read::find(self.agents.name());
        let mut cursor = self
            .agents
            .find(filter)
            .sort(doc! { "_id": 1 })
            .limit(i64::from(page.limit) + 1)
            .await
            .map_err(super::mongo_request_unavailable)?;
        let mut items = Vec::new();
        while let Some(document) = read
            .next(&mut cursor)
            .await
            .map_err(super::mongo_request_unavailable)?
        {
            items.push(read_agent(&document)?);
        }
        let has_more = items.len() > usize::from(page.limit);
        if has_more {
            items.pop();
        }
        let next = has_more.then(|| {
            items
                .last()
                .expect("a bounded page has a last item")
                .id
                .0
                .clone()
        });
        read.complete();
        Ok(Page { items, next })
    }
}
