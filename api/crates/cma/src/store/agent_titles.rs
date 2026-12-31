//! Application assembly for durable Agent title storage.

use cma_core_store::agent_titles::{self, effects::TitleEffects, TitleReadPort};
use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::{Page, PageRequest, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogTurnFacts, AgentTitle, AgentTitleClaim,
        AgentTitleClaimRequest, AgentTitleSource, AgentTitleStore, AgentTitleStoreError,
        AgentTitleTranscript, SetAgentTitleOutcome, StoredAgentTitle,
    },
};
use mongodb::{
    bson::{Document, Timestamp},
    Client, ClientSession, Collection,
};

use super::{
    agent_log_integrity::{read::read_proven_agent, scan_collection, TransactionLogError},
    agent_log_segments::{capture, projection},
    agent_log_telemetry::ScanCaller,
    agent_title_claims::acquire_claim,
    agent_title_writes::{complete_title, set_user_title},
    mongo_read_telemetry::Read,
    sandbox_mongo::MongoSandboxStore,
};

pub(super) use cma_core_store::agent_titles::{map_store_error, unavailable};

impl MongoSandboxStore {
    pub(crate) fn with_title_effect_custody(mut self, enabled: bool) -> Self {
        self.title_effect_custody = enabled;
        self
    }

    pub(crate) fn with_bounded_title_reads(mut self, enabled: bool) -> Self {
        self.bounded_title_reads = enabled;
        self
    }

    fn title_effects(&self) -> TitleEffects<'_> {
        TitleEffects {
            store: self.core(),
            custody: self.title_effect_custody,
            read_agent: super::agents::read_agent,
        }
    }
}

#[async_trait::async_trait]
impl AgentTitleStore for MongoSandboxStore {
    async fn agent_title_effect(
        &self,
        id: &AgentId,
    ) -> Result<layer2_core::sandbox::AgentTitleEffectState, AgentTitleStoreError> {
        self.title_effects().state(id).await
    }
    async fn begin_agent_title_effect(
        &self,
        claim: &AgentTitleClaim,
        intent: &layer2_core::sandbox::AgentTitleEffectIntent,
    ) -> Result<bool, AgentTitleStoreError> {
        self.title_effects().begin(claim, intent).await
    }
    async fn validate_agent_title_effect(
        &self,
        claim: &AgentTitleClaim,
        intent: &layer2_core::sandbox::AgentTitleEffectIntent,
    ) -> Result<bool, AgentTitleStoreError> {
        self.title_effects().validate(claim, intent).await
    }
    async fn accept_agent_title_effect(
        &self,
        claim: &AgentTitleClaim,
        intent: &layer2_core::sandbox::AgentTitleEffectIntent,
        title: &AgentTitle,
    ) -> Result<bool, AgentTitleStoreError> {
        self.title_effects().accept(claim, intent, title).await
    }

    async fn agent_title_candidates(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AgentId>, AgentTitleStoreError> {
        self.core()
            .agent_title_candidates(&TitleSource(self), page)
            .await
    }

    async fn agent_title_transcript(
        &self,
        id: &AgentId,
    ) -> Result<Option<AgentTitleTranscript>, AgentTitleStoreError> {
        self.core()
            .agent_title_transcript(&TitleSource(self), id)
            .await
    }

    async fn acquire_agent_title_claim(
        &self,
        request: &AgentTitleClaimRequest,
        now: std::time::SystemTime,
    ) -> Result<Option<AgentTitleClaim>, AgentTitleStoreError> {
        acquire_claim(self, request, now).await
    }

    async fn complete_agent_title(
        &self,
        claim: &AgentTitleClaim,
        title: &AgentTitle,
        source: AgentTitleSource,
        set_at: String,
    ) -> Result<bool, AgentTitleStoreError> {
        complete_title(self, claim, title, source, set_at).await
    }

    async fn set_user_agent_title(
        &self,
        id: &AgentId,
        title: &AgentTitle,
        set_at: String,
    ) -> Result<SetAgentTitleOutcome, AgentTitleStoreError> {
        set_user_title(self, id, title, set_at).await
    }

    async fn agent_title(
        &self,
        id: &AgentId,
    ) -> Result<Option<StoredAgentTitle>, AgentTitleStoreError> {
        self.core().agent_title(&TitleSource(self), id).await
    }
}

#[cfg(test)]
pub(super) async fn transcript_at_snapshot(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
) -> Result<Option<AgentTitleTranscript>, AgentTitleStoreError> {
    let segmented = crate::store::agent_log_segment_reads::is_segmented(store, agent, session)
        .await
        .map_err(map_store_error)?;
    transcript_at_snapshot_with_format(store, agent, session, segmented).await
}

pub(super) async fn transcript_at_snapshot_with_format(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
    segmented: bool,
) -> Result<Option<AgentTitleTranscript>, AgentTitleStoreError> {
    agent_titles::transcript_at_snapshot_with_format(&TitleSource(store), agent, session, segmented)
        .await
}

pub(super) async fn snapshot_session(
    store: &MongoSandboxStore,
    snapshot_time: Option<Timestamp>,
) -> Result<ClientSession, AgentTitleStoreError> {
    agent_titles::snapshot_session(&store.client, snapshot_time).await
}

pub(super) struct TitleSource<'a>(pub(super) &'a MongoSandboxStore);

impl TitleReadPort for TitleSource<'_> {
    type Capture = capture::CapturedLog;
    type Observation = Read;

    fn client(&self) -> &Client {
        &self.0.client
    }

    fn agent_log(&self) -> &Collection<Document> {
        &self.0.agent_log
    }

    fn bounded_title_reads(&self) -> bool {
        self.0.bounded_title_reads
    }

    fn bounded_log_enabled(&self, agent: &AgentId) -> bool {
        self.0.bounded_log_enabled(agent)
    }

    fn observe_read(&self, collection: &str) -> Read {
        Read::find(collection)
    }

    fn read_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError> {
        super::agents::read_agent(row)
    }

    fn read_entry(&self, row: &Document) -> Result<AgentLogEntry, SandboxStoreError> {
        super::agent_log::read_entry(row)
    }

    async fn read_proven_agent(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Option<(Agent, bool)>, SandboxStoreError> {
        read_proven_agent(self.0, agent, session).await
    }

    async fn scan_complete(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
        visit: impl FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send,
    ) -> Result<(), AgentTitleStoreError> {
        scan_collection(
            ScanCaller::TitleDiscovery,
            &self.0.agent_log,
            &agent.id,
            agent.conversation.last_seq,
            session,
            super::agent_log_integrity::ScanOptions::new(true, self.0.scan_cooperation),
            visit,
        )
        .await
        .map_err(map_log_error)?;
        Ok(())
    }

    async fn capture(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> Result<(Self::Capture, Option<u64>), AgentTitleStoreError> {
        let source = capture::capture(self.0, agent, session, capture::CaptureMode::Snapshot)
            .await
            .map_err(map_log_error)?;
        let turn = source.projection().title_turn;
        Ok((source, turn))
    }

    async fn turn_evidence(
        &self,
        capture: &Self::Capture,
        turn: u64,
        session: &mut ClientSession,
    ) -> Result<Option<Box<AgentLogTurnFacts>>, AgentTitleStoreError> {
        let record = projection::evidence(
            self.0,
            capture.active_head(),
            "turn",
            &turn.to_string(),
            session,
        )
        .await
        .map_err(map_log_error)?;
        Ok(match record {
            Some(projection::EvidenceRecord::Turn { facts }) => Some(facts),
            _ => None,
        })
    }

    async fn points(
        &self,
        capture: &Self::Capture,
        coordinates: &[u64],
        session: &mut ClientSession,
    ) -> Result<Vec<AgentLogEntry>, AgentTitleStoreError> {
        capture::points(
            self.0,
            capture,
            coordinates,
            session,
            capture::CaptureMode::Snapshot,
        )
        .await
        .map_err(map_log_error)
    }
}

pub(super) fn map_log_error(error: TransactionLogError) -> AgentTitleStoreError {
    match error {
        TransactionLogError::Domain(error) => map_store_error(error),
        TransactionLogError::Driver(_) => AgentTitleStoreError::Unavailable,
    }
}

/// The retained effect of an Agent title and its purge.
pub(super) mod effect {
    #[cfg(test)]
    pub(in crate::store) use cma_core_store::agent_title_state::effect::initial_fields;
    pub(in crate::store) use cma_core_store::agent_titles::effects::publication_filter;

    pub(in crate::store) mod purge {
        use super::super::{Document, MongoSandboxStore};
        use crate::store::{agent_log_integrity::TransactionLogError, agent_provenance};
        use cma_core_store::agent_title_state::effect::purge as core;
        use layer2_core::sandbox::Sandbox;

        pub(in crate::store) async fn require_finality(
            store: &MongoSandboxStore,
            rows: &[Document],
            sandbox: Option<&Sandbox>,
            session: &mut mongodb::ClientSession,
        ) -> Result<(), TransactionLogError> {
            let source = core::TitlePurgeSource {
                store: store.core(),
                provenance: &store.agent_creation_provenance,
                read_provenance: |row| agent_provenance::read(row).map(drop),
            };
            core::require_finality(rows, sandbox, session, &source).await
        }
    }
}
