//! Snapshot title reads over certified Agent log evidence.

use std::future::Future;

use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::{Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE},
        Agent, AgentLogEntry, AgentLogKind, AgentLogTurnFacts, AgentTitleEffectState,
        AgentTitleStoreError, AgentTitleTranscript, StoredAgentTitle,
    },
};
use mongodb::{
    bson::{doc, Document, Timestamp},
    options::ReadConcern,
    Client, ClientSession, Collection,
};

use crate::{
    agent_log_segments::read_format, agent_title_state::read_title_state,
    segment_response::ReadObservation, worktrees::rules::finish_page, CoreStore,
};

mod bounded;
pub mod claims;
pub mod effects;
pub mod publication;
pub mod rules;
pub mod title_evidence;
pub mod write_errors;

use rules::{
    title_candidate_needed, title_failure, title_page_lookahead, title_read, title_row,
    title_source, StoreFailure, TitleAttempt, TitleCandidate, TitleFailure, TitleLineage,
    TitleRead, TitleRow, TitleSource,
};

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
    // formal: core — Read one bounded page, keep the Agents that need a title and continue after the last delivered row. | MongoDB driver, Layer 2 Agent and page | Read the page and its transcripts in one snapshot session and pass each stored title state. | agent_titles::rules::title_candidate_needed
    pub async fn agent_title_candidates(
        &self,
        port: &impl TitleReadPort,
        page: &PageRequest,
    ) -> Result<Page<AgentId>, AgentTitleStoreError> {
        let lookahead = page_lookahead(page)?;
        let mut session = snapshot_session(port.client(), None).await?;
        let mut filter = Document::new();
        if let Some(cursor) = &page.cursor {
            filter.insert("_id", doc! { "$gt": cursor });
        }
        let agents = self.agents();
        let mut cursor = agents
            .find(filter)
            .sort(doc! { "_id": 1 })
            .limit(lookahead)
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

        let (documents, last) = finish_page(documents, page.limit);
        let mut items = Vec::new();
        let mut next = None;
        for (index, document) in documents.into_iter().enumerate() {
            let agent = port.read_agent(&document).map_err(map_store_error)?;
            if last == Some(index) {
                next = Some(agent.id.to_string());
            }
            let title_state = read_title_state(&document, &agent)?;
            let source = title_source(read_format(&document).map_err(map_store_error)?.is_some());
            let candidate = TitleCandidate {
                attempt: match &title_state.effect {
                    AgentTitleEffectState::Legacy => TitleAttempt::Legacy,
                    AgentTitleEffectState::Ready => TitleAttempt::Ready,
                    AgentTitleEffectState::LegacyUnknown => TitleAttempt::LegacyUnknown,
                    AgentTitleEffectState::Retained(effect) => {
                        TitleAttempt::Retained(effect.result.as_ref().map(|title| title.as_str()))
                    }
                },
                retry_due: title_state.retry.eligible(mongodb::bson::DateTime::now()),
                stored: title_state.stored.as_ref().map(|title| title.source.into()),
            };
            if !title_candidate_needed(candidate) {
                continue;
            }
            if transcript(port, &agent, &mut session, source)
                .await?
                .is_some()
            {
                items.push(agent.id);
            }
        }
        Ok(Page { items, next })
    }

    // formal: core — Read the Agent and its transcript in one snapshot from the source that its log format selects. | MongoDB driver and Layer 2 Agent | Find the row by its exact ID, decode it and pass the captured format. | agent_titles::rules::title_source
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
        let source = title_source(read_format(&document).map_err(map_store_error)?.is_some());
        transcript(port, &agent, &mut session, source).await
    }

    // formal: blocked — Read one Agent row by its exact ID and return the stored title of its decoded title state. | MongoDB driver | A missing row is NotFound; read_title_state decides over the decoded columns. | agent_titles::a_stored_title_is_read_from_its_own_columns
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

// formal: core — Select the reader that the captured log format allows. | Layer 2 Agent and MongoDB session | Pass the unchanged Agent and session to the selected reader. | agent_titles::rules::title_source
pub async fn transcript_at_snapshot_with_format(
    port: &impl TitleReadPort,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
    segmented: bool,
) -> Result<Option<AgentTitleTranscript>, AgentTitleStoreError> {
    transcript(port, agent, session, title_source(segmented)).await
}

// formal: core — Read the selected source. A complete scan requires the unchanged Agent and checks the owner and creation of every row. | Layer 2 Agent, log entry and MongoDB session | Read the Agent again in the same session, pass each row to the rule and keep the original scan. | agent_titles::rules::title_read
async fn transcript(
    port: &impl TitleReadPort,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
    source: TitleSource,
) -> Result<Option<AgentTitleTranscript>, AgentTitleStoreError> {
    if source == TitleSource::Indexed {
        // A certified segmented projection may prove that no title-eligible
        // turn exists. Do not route that valid result through the legacy
        // complete reader, which intentionally rejects format-2 metadata.
        return bounded::indexed::read(port, agent, session).await;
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
    if title_read(agent, &proven, None, |stored, expected| stored == expected) != TitleRead::Read {
        return Err(AgentTitleStoreError::SequenceConflict);
    }
    let mut logs = Vec::new();
    port.scan_complete(agent, session, |entry| match log_row(agent, &entry, None) {
        TitleRow::Keep => {
            logs.push(entry);
            Ok(())
        }
        TitleRow::OutOfSequence => Err(SandboxStoreError::SequenceConflict),
        TitleRow::ForeignLineage => Err(SandboxStoreError::Corrupt(
            "Agent creation log lineage does not match".into(),
        )),
    })
    .await?;
    Ok(AgentTitleTranscript::from_agent_log(agent, &logs))
}

// formal: core — Judge one log row by its owner, its place and the creation that it names. | Layer 2 Agent and log entry | Borrow the identities of the Agent and of the row. | agent_titles::rules::title_row
fn log_row(agent: &Agent, entry: &AgentLogEntry, read: Option<u64>) -> TitleRow {
    let created = match &entry.kind {
        AgentLogKind::Created {
            workspace_id,
            worktree_id,
        } => Some(TitleLineage {
            workspace: workspace_id.as_str(),
            worktree: worktree_id.as_str(),
        }),
        _ => None,
    };
    title_row(
        agent.id.as_str(),
        entry.agent_id.as_str(),
        entry.seq,
        read,
        created,
        TitleLineage {
            workspace: agent.workspace_id.as_str(),
            worktree: agent.creation_worktree_id().as_str(),
        },
    )
}

// formal: blocked — Open a snapshot session at the optional retained time. | MongoDB driver session builder | The shared builder receives the time unchanged and a driver failure becomes the fixed Unavailable error. | agent_titles::a_snapshot_session_keeps_the_exact_read_time
pub async fn snapshot_session(
    client: &Client,
    snapshot_time: Option<Timestamp>,
) -> Result<mongodb::ClientSession, AgentTitleStoreError> {
    crate::conversation_pending_approvals::snapshot_session(client, snapshot_time)
        .await
        .map_err(unavailable)
}

// formal: core — Accept a page of the supported size without an empty cursor and read one extra row. | Layer 2 page request | Borrow the limit and the cursor. | agent_titles::rules::title_page_lookahead
fn page_lookahead(page: &PageRequest) -> Result<i64, AgentTitleStoreError> {
    title_page_lookahead(page.limit, MAX_PAGE_SIZE, page.cursor.as_deref())
        .ok_or(AgentTitleStoreError::InvalidPage)
}

// Layer 2 declares both errors, so the verifier cannot see them. The two conversions below rename
// their variants one by one; the rule decides which failure a title caller sees.
impl From<SandboxStoreError> for StoreFailure {
    // formal: blocked — Name the six store failures that a title caller can distinguish; all others are one. | Layer 2 store error | The verifier does not see the error; the test names all six and others beside them. | agent_titles::store_failures_keep_their_title_meaning
    fn from(error: SandboxStoreError) -> Self {
        match error {
            SandboxStoreError::NotFound => Self::NotFound,
            SandboxStoreError::Duplicate => Self::Duplicate,
            SandboxStoreError::SequenceConflict => Self::SequenceConflict,
            SandboxStoreError::AgentLogCapacityExceeded => Self::LogCapacity,
            SandboxStoreError::InvalidPage => Self::InvalidPage,
            SandboxStoreError::Corrupt(_) => Self::Corrupt,
            _ => Self::Other,
        }
    }
}

impl From<TitleFailure> for AgentTitleStoreError {
    // formal: blocked — Give each title failure its public error. | Layer 2 title error | The verifier does not see the error; the test names all seven. | agent_titles::store_failures_keep_their_title_meaning
    fn from(failure: TitleFailure) -> Self {
        match failure {
            TitleFailure::NotFound => Self::NotFound,
            TitleFailure::Duplicate => Self::Duplicate,
            TitleFailure::SequenceConflict => Self::SequenceConflict,
            TitleFailure::LogCapacity => Self::AgentLogCapacityExceeded,
            TitleFailure::InvalidPage => Self::InvalidPage,
            TitleFailure::Corrupt => Self::Corrupt,
            TitleFailure::Unavailable => Self::Unavailable,
        }
    }
}

// formal: core — Give each store failure its title failure without the private detail. | Layer 2 store and title errors | Pass the named store failure and return the public error of the selected one. | agent_titles::rules::title_failure
pub fn map_store_error(error: SandboxStoreError) -> AgentTitleStoreError {
    title_failure(error.into()).into()
}

// formal: no decision — Convert a MongoDB driver error to the fixed Unavailable variant.
pub fn unavailable(_: mongodb::error::Error) -> AgentTitleStoreError {
    AgentTitleStoreError::Unavailable
}
