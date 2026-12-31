//! Snapshot title reads over certified Agent log evidence.

use std::future::Future;

use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE},
        Agent, AgentLogEntry, AgentLogTurnFacts, AgentTitleSource, AgentTitleStoreError,
        AgentTitleTranscript, StoredAgentTitle,
    },
};
use mongodb::{
    bson::{doc, Document, Timestamp},
    options::ReadConcern,
    Client, ClientSession, Collection,
};

use crate::{
    agent_log_segments::read_format, agent_title_state::read_title_state,
    segment_response::ReadObservation, CoreStore,
};

mod bounded;
pub mod title_evidence;

pub trait TitleReadPort: Sync {
    type Capture: Send + Sync;
    type Observation: ReadObservation;

    fn client(&self) -> &Client;
    fn agent_log(&self) -> &Collection<Document>;
    fn bounded_title_reads(&self) -> bool;
    fn bounded_log_enabled(&self, agent: &AgentId) -> bool;
    fn observe_read(&self, collection: &str) -> Self::Observation;
    fn read_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError>;
    fn read_entry(&self, row: &Document) -> Result<AgentLogEntry, SandboxStoreError>;

    fn read_proven_agent(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<Option<(Agent, bool)>, SandboxStoreError>> + Send;

    fn scan_complete(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
        visit: impl FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send,
    ) -> impl Future<Output = Result<(), AgentTitleStoreError>> + Send;

    fn capture(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<(Self::Capture, Option<u64>), AgentTitleStoreError>> + Send;

    fn turn_evidence(
        &self,
        capture: &Self::Capture,
        turn: u64,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<Option<Box<AgentLogTurnFacts>>, AgentTitleStoreError>> + Send;

    fn points(
        &self,
        capture: &Self::Capture,
        coordinates: &[u64],
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<Vec<AgentLogEntry>, AgentTitleStoreError>> + Send;
}

impl CoreStore {
    // formal: open — Candidate eligibility, raw cursor advancement, and query bounds require pure rules.
    pub async fn agent_title_candidates(
        &self,
        port: &impl TitleReadPort,
        page: &PageRequest,
    ) -> Result<Page<AgentId>, AgentTitleStoreError> {
        validate_page(page)?;
        let mut session = snapshot_session(port.client(), None).await?;
        let mut filter = Document::new();
        if let Some(cursor) = &page.cursor {
            filter.insert("_id", doc! { "$gt": cursor });
        }
        let agents = self.agents();
        let mut cursor = agents
            .find(filter)
            .sort(doc! { "_id": 1 })
            .limit(i64::from(page.limit) + 1)
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let mut documents = Vec::new();
        while let Some(document) = cursor
            .stream(&mut session)
            .try_next()
            .await
            .map_err(unavailable)?
        {
            documents.push(document);
        }
        drop(cursor);

        let has_more = documents.len() > usize::from(page.limit);
        if has_more {
            documents.pop();
        }
        let mut items = Vec::new();
        let mut last_raw_id = None;
        for document in documents {
            let agent = port.read_agent(&document).map_err(map_store_error)?;
            last_raw_id = Some(agent.id.to_string());
            let title_state = read_title_state(&document, &agent)?;
            let segmented = read_format(&document).map_err(map_store_error)?.is_some();
            if (!title_state.effect.unknown() || title_state.stored.is_none())
                && (title_state.effect.accepted().is_some()
                    || title_state.retry.eligible(mongodb::bson::DateTime::now()))
                && title_state
                    .stored
                    .as_ref()
                    .is_none_or(|title| title.source == AgentTitleSource::Fallback)
                && transcript_at_snapshot_with_format(port, &agent, &mut session, segmented)
                    .await?
                    .is_some()
            {
                items.push(agent.id);
            }
        }
        Ok(Page {
            items,
            next: has_more.then_some(last_raw_id).flatten(),
        })
    }

    // formal: open — Prove the captured format dispatch used by the snapshot transcript reader.
    pub async fn agent_title_transcript(
        &self,
        port: &impl TitleReadPort,
        id: &AgentId,
    ) -> Result<Option<AgentTitleTranscript>, AgentTitleStoreError> {
        let mut session = snapshot_session(port.client(), None).await?;
        let document = self
            .agents()
            .find_one(doc! { "_id": id.as_str() })
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .ok_or(AgentTitleStoreError::NotFound)?;
        let agent = port.read_agent(&document).map_err(map_store_error)?;
        read_title_state(&document, &agent)?;
        let segmented = read_format(&document).map_err(map_store_error)?.is_some();
        transcript_at_snapshot_with_format(port, &agent, &mut session, segmented).await
    }

    // formal: open — Prove the legacy title-state decoder decisions after BSON decoding.
    pub async fn agent_title(
        &self,
        port: &impl TitleReadPort,
        id: &AgentId,
    ) -> Result<Option<StoredAgentTitle>, AgentTitleStoreError> {
        let document = self
            .agents()
            .find_one(doc! { "_id": id.as_str() })
            .await
            .map_err(unavailable)?
            .ok_or(AgentTitleStoreError::NotFound)?;
        let agent = port.read_agent(&document).map_err(map_store_error)?;
        Ok(read_title_state(&document, &agent)?.stored)
    }
}

// formal: open — Prove the legacy fallback admission and source lineage checks.
pub async fn transcript_at_snapshot_with_format(
    port: &impl TitleReadPort,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
    segmented: bool,
) -> Result<Option<AgentTitleTranscript>, AgentTitleStoreError> {
    if segmented {
        if let Some(transcript) = bounded::segmented_read(port, agent, session).await? {
            return Ok(Some(transcript));
        }
        // A certified segmented projection may prove that no title-eligible
        // turn exists. Do not route that valid result through the legacy
        // complete reader, which intentionally rejects format-2 metadata.
        return Ok(None);
    }
    if let Some(transcript) = bounded::read(port, agent, session).await? {
        return Ok(Some(transcript));
    }
    // Complete fallback is still a reader. Validate shared proof without the
    // explicit audit wrapper, whose corruption path persists quarantine.
    let (proven, _) = port
        .read_proven_agent(&agent.id, session)
        .await
        .map_err(map_store_error)?
        .ok_or(AgentTitleStoreError::NotFound)?;
    if &proven != agent {
        return Err(AgentTitleStoreError::SequenceConflict);
    }
    let mut logs = Vec::new();
    port.scan_complete(agent, session, |entry| {
        if entry.agent_id != agent.id {
            return Err(SandboxStoreError::SequenceConflict);
        }
        if let layer2_core::sandbox::AgentLogKind::Created {
            workspace_id,
            worktree_id,
        } = &entry.kind
        {
            if entry.seq != 1
                || workspace_id != &agent.workspace_id
                || worktree_id != agent.creation_worktree_id()
            {
                return Err(SandboxStoreError::Corrupt(
                    "Agent creation log lineage does not match".into(),
                ));
            }
        }
        logs.push(entry);
        Ok(())
    })
    .await?;
    Ok(AgentTitleTranscript::from_agent_log(agent, &logs))
}

// formal: open — Specify the exact optional read timestamp passed to the session builder.
pub async fn snapshot_session(
    client: &Client,
    snapshot_time: Option<Timestamp>,
) -> Result<mongodb::ClientSession, AgentTitleStoreError> {
    let session = client.start_session().snapshot(true);
    let session = match snapshot_time {
        Some(snapshot_time) => session.snapshot_time(snapshot_time),
        None => session,
    };
    session.await.map_err(unavailable)
}

// formal: open — Prove exact page limits and rejection of an empty cursor.
fn validate_page(page: &PageRequest) -> Result<(), AgentTitleStoreError> {
    if page.limit == 0
        || page.limit > MAX_PAGE_SIZE
        || page.cursor.as_ref().is_some_and(String::is_empty)
    {
        Err(AgentTitleStoreError::InvalidPage)
    } else {
        Ok(())
    }
}

// formal: open — Prove the title boundary's domain error classifications.
pub fn map_store_error(error: SandboxStoreError) -> AgentTitleStoreError {
    match error {
        SandboxStoreError::NotFound => AgentTitleStoreError::NotFound,
        SandboxStoreError::Duplicate => AgentTitleStoreError::Duplicate,
        SandboxStoreError::SequenceConflict => AgentTitleStoreError::SequenceConflict,
        SandboxStoreError::AgentLogCapacityExceeded => {
            AgentTitleStoreError::AgentLogCapacityExceeded
        }
        SandboxStoreError::InvalidPage => AgentTitleStoreError::InvalidPage,
        SandboxStoreError::Corrupt(_) => AgentTitleStoreError::Corrupt,
        _ => AgentTitleStoreError::Unavailable,
    }
}

// formal: no decision — Convert a MongoDB driver error to the fixed Unavailable variant.
pub fn unavailable(_: mongodb::error::Error) -> AgentTitleStoreError {
    AgentTitleStoreError::Unavailable
}
