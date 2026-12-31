use crate::{
    agent_log_reader_rules::active_proof_write_confirmed,
    agent_log_segments::{
        active_proof::{signed_revision, ActiveProof},
        corrupt, Head, TransactionLogError, HEADS,
    },
    agent_log_storage::{fence_prepared_active_head, prepared_active_agent_write},
};
use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{self, Document},
    ClientSession, Database,
};
use std::future::Future;

/// The two prepared-certificate fences and replacement on one transaction.
pub trait PublicationStore {
    fn fence_head(
        &mut self,
        head: &Head,
    ) -> impl Future<Output = Result<u64, TransactionLogError>> + Send;

    fn fence_agent(
        &mut self,
        agent_id: &str,
        revision: i64,
        head: &Head,
    ) -> impl Future<Output = Result<u64, TransactionLogError>> + Send;

    fn persist(
        &mut self,
        proof: &ActiveProof,
    ) -> impl Future<Output = Result<(), TransactionLogError>> + Send;
}

// formal: core — Write the certificate after both no-op fences match once. | MongoDB driver | Fence the original Head, check the signed Agent revision, fence the original Agent and only then upsert the certificate. | agent_log_reader_rules::active_proof_write_confirmed
pub async fn publish_with_store(
    store: &mut impl PublicationStore,
    agent: &Agent,
    proof: &ActiveProof,
) -> Result<(), TransactionLogError> {
    let head = proof.head();
    if !active_proof_write_confirmed(store.fence_head(head).await?, false) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let revision = signed_revision(agent.revision)?;
    let matched = store.fence_agent(agent.id.as_str(), revision, head).await?;
    if !active_proof_write_confirmed(matched, false) {
        return Err(SandboxStoreError::Conflict.into());
    }
    store.persist(proof).await
}

pub(super) struct MongoPublication<'a> {
    pub database: &'a Database,
    pub session: &'a mut ClientSession,
}

impl PublicationStore for MongoPublication<'_> {
    // formal: blocked — Replace the Head with itself in the supplied session and return the original matched count. | BSON and MongoDB driver | No choice here. The filter is the whole prepared Head. | agent_log_encoding::driver_writes_return_the_drivers_own_error
    async fn fence_head(&mut self, head: &Head) -> Result<u64, TransactionLogError> {
        // The no-op joins the same Head write that publication uses to fence concurrent writers.
        let heads = majority_collection::<Document>(self.database, HEADS);
        let canonical = bson::serialize_to_document(head).map_err(|_| corrupt())?;
        let result = fence_prepared_active_head(&heads, canonical, self.session)
            .await
            .map_err(TransactionLogError::Driver)?;
        Ok(result.matched_count)
    }

    // formal: core — Fence the original Agent and certified revision in the supplied session. | MongoDB driver | Encode the same identity and revisions and observe the original update result. | agent_log_storage::write_plan::prepared_agent
    async fn fence_agent(
        &mut self,
        agent_id: &str,
        revision: i64,
        head: &Head,
    ) -> Result<u64, TransactionLogError> {
        let agents = majority_collection::<Document>(self.database, "agents");
        let (filter, update) =
            prepared_active_agent_write(agent_id, revision, &head.incarnation, head.revision);
        let result = agents
            .update_one(filter, update)
            .session(&mut *self.session)
            .await
            .map_err(TransactionLogError::Driver)?;
        Ok(result.matched_count)
    }

    // formal: core — Replace the certificate in the supplied session. | MongoDB driver | Forward the original proof and session to its writer. | agent_log_reader_rules::active_proof_write_confirmed
    async fn persist(&mut self, proof: &ActiveProof) -> Result<(), TransactionLogError> {
        proof.persist(self.database, self.session).await
    }
}
