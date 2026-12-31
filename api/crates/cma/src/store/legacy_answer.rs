//! Application authorization, observation and transaction scope for legacy answers.
use super::{
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome, MongoSandboxStore},
    transaction_terminal::GuardedTerminal as _,
};
use cma_core_store::{legacy_answer as core, CoreStore};
use layer2_core::sandbox::{
    store::{AgentLogFinalAnswer, SandboxStoreError},
    Agent, AgentLogEntry,
};
use mongodb::{
    bson::{doc, Document},
    Client, ClientSession, Collection, Database,
};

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

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    super::mongo_request_unavailable(error)
}

pub(in crate::store) async fn advance(
    client: &Client,
    database: &Database,
    agent_id: &str,
    seq: u64,
) -> Result<&'static str> {
    let seq = core::coordinate(seq)?;
    let mut session = client.start_session().await.map_err(unavailable)?;
    start_transaction(&mut session).await.map_err(unavailable)?;
    match CoreStore::new(database.clone())
        .advance_legacy_answer(&AnswerPort, agent_id, seq, &mut session)
        .await
    {
        Ok(status) => match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(status),
            _ => Err(SandboxStoreError::Unavailable(
                "Retry the same preparation after an uncertain commit".into(),
            )),
        },
        Err(error) => {
            if session.abort_guarded().await.is_err() {
                tracing::warn!("Legacy answer preparation abort was not acknowledged");
            }
            Err(error)
        }
    }
}

impl MongoSandboxStore {
    pub(crate) async fn configure_legacy_answer_proofs(
        mut self,
        enabled: bool,
    ) -> std::result::Result<Self, &'static str> {
        if enabled {
            let database = self.client.database(&self.agents.namespace().db);
            if !super::migrations::legacy_answer_proofs::inspect(&database)
                .await?
                .is_empty()
            {
                return Err("legacy answer reads require their completed schema migration");
            }
            let status = database
                .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
                .await
                .map_err(|_| "legacy answer proof read authority unavailable")?;
            let required = doc! {"privileges":[{"resource":{"db":database.name(),"collection":COLLECTION},
            "actions":["find","listIndexes","remove"]}]};
            cma_service_auth::mongodb_authority::verify_shared_schema(
                &status,
                database.name(),
                &required,
            )
            .map_err(|_| "legacy answer proof read authority insufficient")?;
        }
        self.legacy_answer_proofs = enabled;
        Ok(self)
    }
}
