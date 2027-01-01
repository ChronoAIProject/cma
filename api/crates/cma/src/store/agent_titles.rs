//! Application assembly for durable Agent title storage.

use std::borrow::Cow;

use cma_core_store::agent_titles::{
    completion::{GuardedRow, TitleWritePort},
    effects::TitleEffects,
    publication::{publication_fence_write, TitleGuard},
    TitleReadPort,
};
use cma_core_store::guarded::{side_write_generation_filter, RuntimeGenerationField};
use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::{Page, PageRequest, SandboxStoreError},
        AgentTitle, AgentTitleClaim, AgentTitleClaimRequest, AgentTitleSource, AgentTitleStore,
        AgentTitleStoreError, AgentTitleTranscript, Sandbox, SetAgentTitleOutcome,
        StoredAgentTitle,
    },
};
use mongodb::bson::Document;
#[cfg(test)]
use {
    cma_core_store::agent_titles::{map_store_error, transcript_at_snapshot_with_format},
    layer2_core::sandbox::Agent,
};

use super::{
    agent_log_segments::{source_keys::CmaReadPort, StoreLogs},
    sandbox_mongo::MongoSandboxStore,
};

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
            .agent_title_candidates(&TitleSource::new(self), page)
            .await
    }

    async fn agent_title_transcript(
        &self,
        id: &AgentId,
    ) -> Result<Option<AgentTitleTranscript>, AgentTitleStoreError> {
        self.core()
            .agent_title_transcript(&TitleSource::new(self), id)
            .await
    }

    async fn acquire_agent_title_claim(
        &self,
        request: &AgentTitleClaimRequest,
        now: std::time::SystemTime,
    ) -> Result<Option<AgentTitleClaim>, AgentTitleStoreError> {
        self.core()
            .acquire_agent_title_claim(
                &self.client,
                &TitleSource::new(self),
                || TitleSource::owned(self),
                request,
                self.title_effect_custody,
                now,
            )
            .await
    }

    async fn complete_agent_title(
        &self,
        claim: &AgentTitleClaim,
        title: &AgentTitle,
        source: AgentTitleSource,
        set_at: String,
    ) -> Result<bool, AgentTitleStoreError> {
        self.core()
            .complete_agent_title(
                &TitleSource::new(self),
                || TitleSource::owned(self),
                claim,
                title,
                source,
                set_at,
            )
            .await
    }

    async fn set_user_agent_title(
        &self,
        id: &AgentId,
        title: &AgentTitle,
        set_at: String,
    ) -> Result<SetAgentTitleOutcome, AgentTitleStoreError> {
        self.core()
            .set_user_agent_title(
                &TitleSource::new(self),
                || TitleSource::owned(self),
                id,
                title,
                set_at,
            )
            .await
    }

    async fn agent_title(
        &self,
        id: &AgentId,
    ) -> Result<Option<StoredAgentTitle>, AgentTitleStoreError> {
        self.core().agent_title::<CmaReadPort>(id).await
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
    transcript_at_snapshot_with_format(&TitleSource::new(store), agent, session, segmented).await
}

pub(super) struct TitleSource<'a>(Cow<'a, MongoSandboxStore>);

impl<'a> TitleSource<'a> {
    pub(super) fn new(store: &'a MongoSandboxStore) -> Self {
        Self(Cow::Borrowed(store))
    }
}

impl TitleSource<'static> {
    fn owned(store: &MongoSandboxStore) -> Self {
        Self(Cow::Owned(store.clone()))
    }
}

impl TitleReadPort for TitleSource<'_> {
    type Application = MongoSandboxStore;
    type Reads = CmaReadPort;

    fn logs(&self) -> StoreLogs<'_> {
        self.0.logs()
    }

    fn bounded_title_reads(&self) -> bool {
        self.0.bounded_title_reads
    }
}

impl TitleWritePort for TitleSource<'_> {
    fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
        super::sandboxes::read_sandbox(row)
    }

    fn guard_filter(
        id: &str,
        row: GuardedRow,
        guard: TitleGuard,
    ) -> Result<Document, AgentTitleStoreError> {
        let field = match row {
            GuardedRow::Sandbox => RuntimeGenerationField::SandboxProvision,
            GuardedRow::Agent => RuntimeGenerationField::AgentConversation,
        };
        side_write_generation_filter(
            id,
            field,
            guard.generation,
            guard.predicate,
            &publication_fence_write(),
        )
        .map_err(|_| AgentTitleStoreError::Corrupt)
    }
}

/// The retained effect of an Agent title and its purge.
pub(super) mod effect {
    #[cfg(test)]
    pub(in crate::store) use cma_core_store::agent_title_state::effect::initial_fields;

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
