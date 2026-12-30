//! A separately versioned, revision-bound proof of the original active BSON.
//! Older writers invalidate it automatically by advancing the log head.
use super::{corrupt, Head};
use crate::store::{
    agent_log_integrity::TransactionLogError,
    durability::majority_collection,
    sandbox_mongo::MongoSandboxStore,
    task_audit::{measure_evidence_read, EvidenceRead},
};
pub(super) use cma_core_store::agent_log_storage::active_proof_record::ActiveProof;
use cma_core_store::agent_log_storage::active_proof_record::{self, ActiveProofStorageError};
pub(in crate::store) use cma_core_store::agent_log_storage::ACTIVE_PROOFS as COLLECTION;
use mongodb::{
    bson::{doc, Binary, Document},
    ClientSession,
};

pub(super) async fn persist(
    proof: &ActiveProof,
    store: &MongoSandboxStore,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    proof.validate()?;
    let database = store.client.database(&store.agents.namespace().db);
    persist_database(proof, &database, session).await
}

async fn persist_database(
    proof: &ActiveProof,
    database: &mongodb::Database,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    proof
        .persist_database(database, session)
        .await
        .map_err(proof_storage_error)
}

fn proof_storage_error(error: ActiveProofStorageError) -> TransactionLogError {
    match error {
        ActiveProofStorageError::Domain(error) => TransactionLogError::Domain(error),
        ActiveProofStorageError::Driver(error) => TransactionLogError::Driver(error),
    }
}

pub(super) async fn read(
    store: &MongoSandboxStore,
    head: &Head,
    agent_revision: u64,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<Binary>, TransactionLogError> {
    let database = store.client.database(&store.agents.namespace().db);
    read_database(&database, head, agent_revision, session, snapshot).await
}

/// Advance a current certificate in the transaction that claims unchanged log
/// state. A missing or older certificate still takes the ordinary scan path.
pub(in crate::store) async fn carry_claim(
    store: &MongoSandboxStore,
    head: &Head,
    current: &layer2_core::sandbox::Agent,
    claimed: &layer2_core::sandbox::Agent,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    if !store.active_log_proofs || current.conversation != claimed.conversation {
        return Ok(());
    }
    if let Some(leaves) = read(store, head, current.revision, session, false).await? {
        let proof = ActiveProof::new(head, claimed.revision, leaves)?;
        persist(&proof, store, session).await?;
    }
    Ok(())
}

async fn read_database(
    database: &mongodb::Database,
    head: &Head,
    agent_revision: u64,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<Binary>, TransactionLogError> {
    let _ = i64::try_from(agent_revision).map_err(|_| corrupt())?;
    let rows = majority_collection::<Document>(database, COLLECTION);
    let query = crate::store::stale_turns::find_with_proof_budget(
        &rows,
        doc! {"_id": &head.agent_id},
        session,
        snapshot,
    );
    let row = measure_evidence_read(EvidenceRead::SegmentedPoint, query)
        .await
        .map_err(TransactionLogError::Driver)?;
    decode_optional(row, head, agent_revision)
}

pub(super) fn decode_optional(
    row: Option<Document>,
    head: &Head,
    agent_revision: u64,
) -> Result<Option<Binary>, TransactionLogError> {
    active_proof_record::decode_optional(row, head, agent_revision).map_err(Into::into)
}

impl MongoSandboxStore {
    pub(crate) async fn configure_active_log_proofs(
        mut self,
        enabled: bool,
    ) -> Result<Self, &'static str> {
        if enabled {
            let database = self.client.database(&self.agents.namespace().db);
            let status = database
                .run_command(doc! {"connectionStatus":1, "showPrivileges":true})
                .await
                .map_err(|_| "Agent log active proof authority unavailable")?;
            let required = doc! {"privileges":[{"resource":{"db":database.name(),"collection":COLLECTION},
            "actions":["find","insert","update","remove","listIndexes"]}]};
            cma_service_auth::mongodb_authority::verify_shared_schema(
                &status,
                database.name(),
                &required,
            )
            .map_err(|_| "Agent log active proof authority incomplete")?;
            if !crate::store::migrations::agent_log_active_proofs::inspect(&database)
                .await?
                .is_empty()
            {
                return Err("Agent log active proof schema must be migrated");
            }
        }
        self.active_log_proofs = enabled;
        Ok(self)
    }
}

mod prepare;
pub(in crate::store) use prepare::prepare;

#[cfg(test)]
impl MongoSandboxStore {
    pub(crate) async fn with_prepared_active_proof_for_test(
        mut self,
        id: &layer2_core::AgentId,
    ) -> Self {
        let db = self.client.database(&self.agents.namespace().db);
        prepare(&self.client, &db, id.as_str()).await.unwrap();
        self.active_log_proofs = true;
        self
    }
}
