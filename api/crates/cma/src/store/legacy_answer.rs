//! Application authorization and observation for legacy answers.
use super::sandbox_mongo::MongoSandboxStore;
use cma_core_store::{legacy_answer as core, CoreStore};
use cma_service_auth::mongodb_authority::verify_shared_schema;
use layer2_core::sandbox::{
    store::{AgentLogFinalAnswer, SandboxStoreError},
    Agent, AgentLogEntry,
};
use mongodb::{bson::Document, ClientSession, Collection, Database};

pub(super) use core::COLLECTION;
type Result<T> = std::result::Result<T, SandboxStoreError>;

struct AnswerPort;

impl core::LegacyAnswerPort for AnswerPort {
    fn unavailable(&self, error: mongodb::error::Error) -> SandboxStoreError {
        super::mongo_request_unavailable(error)
    }

    fn read_agent(&self, row: &Document) -> Result<Agent> {
        super::agents::read_agent(row)
    }

    fn read_entry(&self, row: &Document) -> Result<AgentLogEntry> {
        super::agent_log::read_entry(row)
    }

    async fn find_current(
        &self,
        agents: &Collection<Document>,
        filter: Document,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> mongodb::error::Result<Option<Document>> {
        super::stale_turns::find_with_proof_budget(agents, filter, session, snapshot).await
    }

    async fn erasing(
        &self,
        database: &Database,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        super::account_deletions::erasing_in_session(database, &agent.owner, session).await
    }

    async fn fence_subject(
        &self,
        database: &Database,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        super::account_deletions::fence_subject_in_session(database, &agent.owner, session).await
    }
}

pub(super) async fn read(
    store: &MongoSandboxStore,
    expected: &Agent,
    seq: u64,
    session: &mut ClientSession,
) -> Result<Option<AgentLogFinalAnswer>> {
    store
        .core()
        .read_legacy_answer(
            &AnswerPort,
            &store.agents,
            &store.agent_log,
            expected,
            seq,
            session,
        )
        .await
}

pub(in crate::store) async fn advance(
    database: &Database,
    agent_id: &str,
    seq: u64,
) -> Result<&'static str> {
    CoreStore::new(database.clone())
        .prepare_legacy_answer(&AnswerPort, agent_id, seq)
        .await
}

impl MongoSandboxStore {
    pub(crate) async fn configure_legacy_answer_proofs(
        mut self,
        enabled: bool,
    ) -> std::result::Result<Self, &'static str> {
        if enabled {
            let database = self.client.database(&self.agents.namespace().db);
            let missing = super::migrations::legacy_answer_proofs::inspect(&database).await?;
            CoreStore::new(database)
                .require_proof_reads(missing.is_empty(), |status, name, required| {
                    verify_shared_schema(status, name, required).is_ok()
                })
                .await?;
        }
        self.legacy_answer_proofs = enabled;
        Ok(self)
    }
}
