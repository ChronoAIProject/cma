//! Read the Agents of one Sandbox through the caller's read accounting.

use super::agent_rules::decoded_rows;
use crate::sandbox_transactions::ApplyError;
use crate::segment_response::ReadObservation;
use crate::worktrees::rules::{finish_page, page_read_limit};
use crate::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Cursor};

pub enum LifecycleLoadError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<LifecycleLoadError> for ApplyError {
    // formal: blocked — Keep the error in the same variant. | MongoDB driver error | The driver error has no verified form. Each variant keeps its kind, nothing is chosen. | stored_kinds::every_error_keeps_its_kind_and_text
    fn from(error: LifecycleLoadError) -> Self {
        match error {
            LifecycleLoadError::Domain(error) => Self::Domain(error),
            LifecycleLoadError::Driver(error) => Self::Driver(error),
        }
    }
}

impl CoreStore {
    /// Read one page of a Sandbox's Agents in ID order.
    ///
    /// `observe` counts one read of this collection. An incomplete read counts as failed.
    // formal: blocked — Refuse an invalid page size, then deliver the page and its continuation. | MongoDB cursor and BSON | Decided by worktrees::rules::page_read_limit and worktrees::rules::finish_page. | unanswered_reads::an_unread_agent_list_is_not_an_empty_one
    pub async fn sandbox_agent_page<O: ReadObservation>(
        &self,
        sandbox_id: &SandboxId,
        page: &PageRequest,
        observe: impl FnOnce(&str) -> O,
        next_row: impl for<'a> Fn(
            &'a mut O,
            &'a mut Cursor<Document>,
        ) -> BoxFuture<'a, mongodb::error::Result<Option<Document>>>,
        decode_agent: impl Fn(&Document) -> Result<Agent, SandboxStoreError>,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        let limit =
            page_read_limit(page.limit, MAX_PAGE_SIZE).ok_or(SandboxStoreError::InvalidPage)?;
        let mut filter = doc! { "sandbox_id": sandbox_id.as_str() };
        if let Some(cursor) = &page.cursor {
            filter.insert("_id", doc! { "$gt": cursor });
        }
        let agents = self.agents();
        let mut read = observe(agents.name());
        let mut cursor = agents
            .find(filter)
            .sort(doc! { "_id": 1 })
            .limit(limit)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let mut items = Vec::new();
        while let Some(document) = next_row(&mut read, &mut cursor)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        {
            items.push(decode_agent(&document)?);
        }
        let (items, continuation) = finish_page(items, page.limit);
        let next = continuation.map(|index| items[index].id.0.clone());
        read.complete();
        Ok(Page { items, next })
    }

    /// Read every Agent of a Sandbox in ID order on the caller's session.
    ///
    /// `observe` counts one read of this collection. An incomplete read counts as failed.
    // formal: blocked — Read all rows of the Sandbox before the first one is decoded. | MongoDB session cursor and BSON | Decided by lifecycle_execution::agent_rules::decoded_rows. | unanswered_reads::an_unread_agent_list_is_not_an_empty_one
    pub async fn load_sandbox_agents<O: ReadObservation>(
        &self,
        sandbox_id: &SandboxId,
        session: &mut ClientSession,
        observe: impl FnOnce(&str) -> O,
        decode_agent: impl Fn(&Document) -> Result<Agent, SandboxStoreError>,
    ) -> Result<Vec<Agent>, LifecycleLoadError> {
        let agents = self.agents();
        let mut read = observe(agents.name());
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
        let agents = decoded_rows(&documents, decode_agent).map_err(LifecycleLoadError::Domain)?;
        read.complete();
        Ok(agents)
    }
}
