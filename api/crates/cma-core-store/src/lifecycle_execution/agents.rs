//! Read the Agents of one Sandbox through the caller's read accounting.

use crate::sandbox_transactions::ApplyError;
use crate::segment_response::ReadObservation;
use crate::worktrees::rules::{finish_page, page_read_limit};
use crate::CoreStore;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Cursor};
use std::future::Future;

pub enum LifecycleLoadError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<LifecycleLoadError> for ApplyError {
    // formal: no decision — Keep the error in the same variant.
    fn from(error: LifecycleLoadError) -> Self {
        match error {
            LifecycleLoadError::Domain(error) => Self::Domain(error),
            LifecycleLoadError::Driver(error) => Self::Driver(error),
        }
    }
}

/// Read accounting that also counts the rows of a read without a session.
pub trait AgentListObservation: ReadObservation {
    fn next_page_row(
        &mut self,
        cursor: &mut Cursor<Document>,
    ) -> impl Future<Output = mongodb::error::Result<Option<Document>>> + Send;
}

/// The caller's read accounting and Agent decoder.
pub trait SandboxAgentRecords: Sync {
    type Observation: AgentListObservation;

    /// Count one read of this collection. An incomplete read counts as failed.
    fn observe_agents(&self, collection: &str) -> Self::Observation;
    fn decode_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError>;
}

impl CoreStore {
    /// Read one page of a Sandbox's Agents in ID order.
    // formal: blocked — Refuse an invalid page size, then deliver the page and its continuation. | MongoDB cursor and BSON | Decided by worktrees::rules::page_read_limit and worktrees::rules::finish_page. | unanswered_reads::an_unread_agent_list_is_not_an_empty_one
    pub async fn sandbox_agent_page(
        &self,
        records: &impl SandboxAgentRecords,
        sandbox_id: &SandboxId,
        page: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        let limit =
            page_read_limit(page.limit, MAX_PAGE_SIZE).ok_or(SandboxStoreError::InvalidPage)?;
        let mut filter = doc! { "sandbox_id": sandbox_id.as_str() };
        if let Some(cursor) = &page.cursor {
            filter.insert("_id", doc! { "$gt": cursor });
        }
        let agents = self.agents();
        let mut read = records.observe_agents(agents.name());
        let mut cursor = agents
            .find(filter)
            .sort(doc! { "_id": 1 })
            .limit(limit)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let mut items = Vec::new();
        while let Some(document) = read
            .next_page_row(&mut cursor)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        {
            items.push(records.decode_agent(&document)?);
        }
        let (items, continuation) = finish_page(items, page.limit);
        let next = continuation.map(|index| items[index].id.0.clone());
        read.complete();
        Ok(Page { items, next })
    }

    /// Read every Agent of a Sandbox in ID order on the caller's session.
    // formal: no decision — Read all rows of the Sandbox, then decode each of them.
    pub async fn load_sandbox_agents(
        &self,
        records: &impl SandboxAgentRecords,
        sandbox_id: &SandboxId,
        session: &mut ClientSession,
    ) -> Result<Vec<Agent>, LifecycleLoadError> {
        let agents = self.agents();
        let mut read = records.observe_agents(agents.name());
        let mut cursor = agents
            .find(doc! { "sandbox_id": sandbox_id.as_str() })
            .sort(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(LifecycleLoadError::Driver)?;
        let mut documents = Vec::new();
        while let Some(document) = read
            .next(&mut cursor, session)
            .await
            .map_err(LifecycleLoadError::Driver)?
        {
            documents.push(document);
        }
        let agents = documents
            .iter()
            .map(|row| records.decode_agent(row))
            .collect::<Result<Vec<_>, _>>()
            .map_err(LifecycleLoadError::Domain)?;
        read.complete();
        Ok(agents)
    }
}
