use super::{publish_prepared, read_current, read_database, rules::prepared_leaves, scan};
use crate::{
    agent_log_reader_rules::PreparedActiveProof,
    agent_log_segments::{
        active_proof::ActiveProof, corrupt, read_observation::ReadPort, Head, TransactionLogError,
    },
};
use layer2_core::sandbox::Agent;
use mongodb::{
    bson::{spec::BinarySubtype, Binary},
    ClientSession, Database,
};
use std::{future::Future, marker::PhantomData};

/// Certificate operations on the caller's transaction.
pub trait PreparationStore {
    fn current(
        &mut self,
        agent_id: &str,
    ) -> impl Future<Output = Result<(Agent, Head), TransactionLogError>> + Send;

    fn read_certificate(
        &mut self,
        head: &Head,
        agent_revision: u64,
    ) -> impl Future<Output = Result<Option<Binary>, TransactionLogError>> + Send;

    fn scan_leaves(
        &mut self,
        agent: &Agent,
        head: &Head,
    ) -> impl Future<Output = Result<Binary, TransactionLogError>> + Send;

    fn publish_certificate(
        &mut self,
        agent: &Agent,
        proof: &ActiveProof,
    ) -> impl Future<Output = Result<(), TransactionLogError>> + Send;
}

// formal: core — Publish only for an absent certificate, after validating the complete tail. | MongoDB driver | Read current state, read the retained certificate, scan leaves and construct the valid candidate on the original transaction before applying the disposition. | agent_log_segments::active_proof::prepare::rules::prepared_leaves
pub async fn prepare_with_store(
    store: &mut impl PreparationStore,
    agent_id: &str,
) -> Result<ActiveProof, TransactionLogError> {
    let (agent, head) = store.current(agent_id).await?;
    let existing = store.read_certificate(&head, agent.revision).await?;
    let leaves = store.scan_leaves(&agent, &head).await?;
    let proof = ActiveProof::new(&head, agent.revision, leaves)?;
    let retained = existing.as_ref().map(|value| {
        (
            value.subtype == BinarySubtype::Generic,
            value.bytes.as_slice(),
        )
    });
    match prepared_leaves(retained, &proof.leaves().bytes) {
        PreparedActiveProof::Publish => store.publish_certificate(&agent, &proof).await?,
        PreparedActiveProof::Retain => {}
        PreparedActiveProof::Conflict => return Err(corrupt().into()),
    }
    Ok(proof)
}

pub(super) struct MongoPreparation<'a, P> {
    pub database: &'a Database,
    pub session: &'a mut ClientSession,
    pub read_port: PhantomData<P>,
}

impl<P: ReadPort> PreparationStore for MongoPreparation<'_, P> {
    // formal: core — Read the Agent and segment state for this transaction. | MongoDB driver | Forward the database, exact Agent ID and caller session to the current read with snapshot disabled. | agent_log_segments::active_proof::prepare::rules::preceding_ordinal
    async fn current(&mut self, agent_id: &str) -> Result<(Agent, Head), TransactionLogError> {
        read_current::<P>(self.database, agent_id, self.session, false).await
    }

    // formal: core — Read the certificate for the observed Head and Agent revision. | MongoDB driver | Forward the original coordinates and session to the measured point read with snapshot disabled. | agent_log_segments::active_proof::rules::signed_agent_revision
    async fn read_certificate(
        &mut self,
        head: &Head,
        agent_revision: u64,
    ) -> Result<Option<Binary>, TransactionLogError> {
        read_database::<P>(self.database, head, agent_revision, self.session, false).await
    }

    // formal: core — Read the exact active tail on this transaction. | MongoDB driver | Forward the original Agent, Head and caller session to the tail scan. | agent_log_segments::active_proof::prepare::rules::prepared_tail_row
    async fn scan_leaves(
        &mut self,
        agent: &Agent,
        head: &Head,
    ) -> Result<Binary, TransactionLogError> {
        scan(self.database, agent, head, self.session).await
    }

    // formal: core — Publish the certificate on the original transaction. | MongoDB driver | Forward the observed Agent, newly constructed proof and caller session to the prepared writer. | agent_log_reader_rules::active_proof_write_confirmed
    async fn publish_certificate(
        &mut self,
        agent: &Agent,
        proof: &ActiveProof,
    ) -> Result<(), TransactionLogError> {
        publish_prepared(self.database, agent, proof, self.session).await
    }
}
