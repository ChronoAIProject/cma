//! CMA configuration and transaction adapters for revision-bound active proofs.
use super::{corrupt, Head};
use crate::store::{
    agent_log_integrity::TransactionLogError,
    sandbox_mongo::MongoSandboxStore,
    task_audit::{measure_evidence_read, EvidenceRead},
};
use cma_core_store::agent_log_segments::active_proof::read_row;
pub(super) use cma_core_store::agent_log_segments::active_proof::{decode_optional, ActiveProof};
pub(in crate::store) use cma_core_store::agent_log_storage::ACTIVE_PROOFS as COLLECTION;
use mongodb::{
    bson::{doc, Binary},
    ClientSession,
};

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
        let database = store.client.database(&store.agents.namespace().db);
        proof.persist(&database, session).await?;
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
    let row = measure_evidence_read(
        EvidenceRead::SegmentedPoint,
        read_row(database, &head.agent_id, session, snapshot),
    )
    .await
    .map_err(TransactionLogError::Driver)?;
    decode_optional(row, head, agent_revision)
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
