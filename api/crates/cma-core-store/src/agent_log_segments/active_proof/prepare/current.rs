use super::rules::preceding_ordinal;
use crate::{
    agent_log_segments::{
        corrupt, projection, read_observation::ReadPort, reads::metadata, Head,
        TransactionLogError, PROJECTIONS,
    },
    agent_log_storage::read_plan::agent_point,
    stale_turns::proof_budget::find_with_proof_budget,
};
use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Database,
};
use std::{future::Future, marker::PhantomData};

/// The captured reads needed before preparing an active certificate.
pub trait CurrentStore {
    fn read_agent(
        &mut self,
        agent_id: &str,
    ) -> impl Future<Output = Result<(Document, Agent), TransactionLogError>> + Send;

    fn read_head(
        &mut self,
        aggregate: &Document,
    ) -> impl Future<Output = Result<Head, TransactionLogError>> + Send;

    fn validate_projection(
        &mut self,
        agent_id: &str,
        agent: &Agent,
        head: &Head,
    ) -> impl Future<Output = Result<(), TransactionLogError>> + Send;

    fn validate_preceding(
        &mut self,
        head: &Head,
        ordinal: i64,
    ) -> impl Future<Output = Result<(), TransactionLogError>> + Send;
}

// formal: core — Validate the captured projection before following the original immediate predecessor. | MongoDB driver | Read the Agent and Head, validate the original projection and only check a preceding seal at the proved ordinal. | agent_log_segments::active_proof::prepare::rules::preceding_ordinal
pub async fn current_with_store(
    store: &mut impl CurrentStore,
    agent_id: &str,
) -> Result<(Agent, Head), TransactionLogError> {
    let (row, agent) = store.read_agent(agent_id).await?;
    let head = store.read_head(&row).await?;
    store.validate_projection(agent_id, &agent, &head).await?;
    if let Some(ordinal) = preceding_ordinal(head.active_ordinal) {
        store.validate_preceding(&head, ordinal).await?;
    }
    Ok((agent, head))
}

pub(super) struct MongoCurrent<'a, P> {
    pub database: &'a Database,
    pub session: &'a mut ClientSession,
    pub snapshot: bool,
    pub read_port: PhantomData<P>,
}

impl<P: ReadPort> CurrentStore for MongoCurrent<'_, P> {
    // formal: core — Read the Agent with this exact identity at the caller's read concern. | MongoDB driver and BSON | Read and decode it on the caller's session and report an absent row as not found. | agent_log_storage::read_plan::agent_point
    async fn read_agent(
        &mut self,
        agent_id: &str,
    ) -> Result<(Document, Agent), TransactionLogError> {
        let agents = majority_collection::<Document>(self.database, "agents");
        let point = agent_point(agent_id, self.snapshot);
        let row = find_with_proof_budget(
            &agents,
            doc! { (point.identity.0): point.identity.1 },
            self.session,
            point.snapshot,
        )
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or(SandboxStoreError::NotFound)?;
        let agent = P::read_agent(&row)?;
        Ok((row, agent))
    }

    // formal: core — Read the Head for the original Agent aggregate. | MongoDB driver | Forward the exact aggregate and snapshot on the same session to the existing Head reader. | agent_log_segments::reads::metadata::head::head_decision
    async fn read_head(&mut self, aggregate: &Document) -> Result<Head, TransactionLogError> {
        metadata::read_head_inner::<P>(
            self.database,
            None,
            aggregate,
            self.session,
            self.snapshot,
            None,
            None,
            None,
        )
        .await
    }

    // formal: core — Read and validate the projection for the original Agent and captured Head. | MongoDB driver | Use the requested Agent ID and pass the exact returned document into the projection validator. | agent_log_segments::projection::identity::plan_projection_read
    async fn validate_projection(
        &mut self,
        agent_id: &str,
        agent: &Agent,
        head: &Head,
    ) -> Result<(), TransactionLogError> {
        let projections = majority_collection::<Document>(self.database, PROJECTIONS);
        let row = find_with_proof_budget(
            &projections,
            doc! { "_id": agent_id },
            self.session,
            self.snapshot,
        )
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or_else(corrupt)?;
        projection::validate_projection::<P>(row, agent, head)?;
        Ok(())
    }

    // formal: core — Validate the exact seal immediately before the captured Head. | MongoDB driver | Read that ordinal on the same snapshot, match its address and require that it ends where the Head starts. | rules::segment_link
    async fn validate_preceding(
        &mut self,
        head: &Head,
        ordinal: i64,
    ) -> Result<(), TransactionLogError> {
        metadata::seal_at_from::<P>(
            self.database,
            head,
            ordinal,
            self.session,
            self.snapshot,
            None,
        )
        .await?
        .precedes(head)?;
        Ok(())
    }
}
