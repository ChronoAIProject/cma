//! Gap-free Mongo log for agent conversation and tool events.

use super::agent_log_integrity::TransactionLogError;
pub(super) use super::agent_log_integrity::{
    scan_complete_log_with_session, scan_complete_log_with_snapshot_session,
};
use super::agent_log_reads::{read_window, snapshot_session, Window};
use super::agent_log_segment_reads::{transcript_page, AnswerReader, LEGACY_PAGES};
use super::agent_log_segments::capture::CaptureMode;
use super::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};
use crate::store::agent_log_telemetry::ScanCaller;
use crate::telemetry::work::published;
pub(super) use cma_core_store::agent_log_codec::{log_document, log_id, read_entry};
use cma_core_store::{
    agent_log_segments::answer,
    agent_log_storage::{
        append::{self, Appended},
        append_readback,
    },
};
use futures_util::future::BoxFuture;
use layer2_core::ids::AgentId;
use layer2_core::sandbox::store::{AgentLogStore, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind};
use mongodb::ClientSession;
use std::slice::from_ref;
mod indexes;
pub(super) mod keyed {
    //! Bind the shared keyed append to the writer lock and the suggestions of the application.
    use super::{enqueue_suggestions, MongoSandboxStore};
    use cma_core_store::agent_log_segments::keyed as shared;
    use layer2_core::{
        ids::AgentId,
        sandbox::{
            store::{AgentLogPublicationIdentity, SandboxStoreError},
            AgentLogEntry, AgentLogKind,
        },
    };

    pub(in crate::store) use shared::prepare;
    #[cfg(test)]
    pub(in crate::store) use shared::{after_unknown, Attempt};

    // formal: no decision — Supply the application's writer lock and its suggestions.
    pub(super) async fn append(
        store: &MongoSandboxStore,
        id: &AgentId,
        identity: &AgentLogPublicationIdentity,
        kind: AgentLogKind,
    ) -> Result<AgentLogEntry, SandboxStoreError> {
        let writer = store.agent_writes.lock(id);
        shared::append(
            store.logs(),
            writer,
            id,
            identity,
            &kind,
            enqueue_suggestions,
        )
        .await
    }
}
#[cfg(test)]
mod receipt_tests;
#[cfg(test)]
pub(super) use indexes::agent_log_indexes;
pub(super) use indexes::ensure_indexes;

// formal: no decision — Queue suggestions with the application's own policy.
fn enqueue_suggestions<'a>(
    store: &'a MongoSandboxStore,
    agent: &'a Agent,
    logs: &'a [AgentLogEntry],
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>> {
    Box::pin(super::suggestions::enqueue(store, agent, logs, session))
}

/// The shared append in a transaction that its test ends.
#[cfg(test)]
pub(in crate::store) async fn append_in_transaction(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    id: &AgentId,
    appended_at: String,
    kind: AgentLogKind,
) -> Result<AgentLogEntry, TransactionLogError> {
    let (at, enqueue) = (appended_at.as_str(), enqueue_suggestions);
    append::append_in_transaction(
        store.logs(),
        ScanCaller::Other,
        session,
        id,
        at,
        &kind,
        enqueue,
    )
    .await
}

#[async_trait::async_trait]
impl AgentLogStore for MongoSandboxStore {
    async fn append_agent_log_keyed(
        &self,
        agent_id: &AgentId,
        identity: &layer2_core::sandbox::store::AgentLogPublicationIdentity,
        kind: AgentLogKind,
    ) -> Result<AgentLogEntry, SandboxStoreError> {
        keyed::append(self, agent_id, identity, kind).await
    }
    async fn agent_latest_started_turn(
        &self,
        agent: &Agent,
    ) -> Result<Option<u64>, SandboxStoreError> {
        append_readback::latest_turn(self.logs(), agent, ScanCaller::CommandAdmission).await
    }

    async fn append_agent_log(
        &self,
        agent_id: &AgentId,
        appended_at: String,
        kind: AgentLogKind,
    ) -> Result<AgentLogEntry, SandboxStoreError> {
        self.prepare_fleet_log(agent_id).await;
        let (at, enqueue) = (appended_at.as_str(), enqueue_suggestions);
        let unknown =
            match append::append(self.logs(), ScanCaller::Other, agent_id, at, &kind, enqueue)
                .await?
            {
                Appended::Stored(entry) => {
                    published(from_ref(&entry), "committed");
                    return Ok(entry);
                }
                Appended::Unknown(unknown) => unknown,
            };
        let commit_error = unknown.error.clone();
        let store = self.clone();
        wait_for_reconciliation("agent log commit", async move {
            let proof = ScanCaller::UnknownCommitProof;
            let confirmed = unknown.read_back(store.logs(), proof).await?;
            published(from_ref(&confirmed), "reconciled");
            Ok(confirmed)
        })
        .await
        .map_err(|deadline| {
            SandboxStoreError::Unavailable(format!("{deadline}; ambiguous commit: {commit_error}"))
        })?
    }

    async fn agent_log(
        &self,
        agent_id: &AgentId,
        after: u64,
        limit: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        read_window(self.logs(), agent_id, Window::Page { after, limit }).await
    }

    async fn agent_log_range(
        &self,
        agent_id: &AgentId,
        after: u64,
        through: u64,
        limit: u16,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        let window = Window::Range {
            after,
            through,
            limit,
        };
        read_window(self.logs(), agent_id, window).await
    }

    async fn agent_log_answer_range(
        &self,
        agent: &Agent,
        after: u64,
        limit: u16,
        byte_budget: usize,
    ) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
        super::agent_log_reads::read_answer_range(self.logs(), agent, after, limit, byte_budget)
            .await
    }

    async fn agent_log_entry(
        &self,
        agent_id: &AgentId,
        sequence: u64,
    ) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
        super::agent_log_store::point(self.logs(), agent_id, sequence).await
    }

    async fn visit_agent_log_range(
        &self,
        agent_id: &AgentId,
        after: u64,
        through: u64,
        limit: u16,
        visit: &mut (dyn FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send),
    ) -> Result<(), SandboxStoreError> {
        super::agent_log_store::visit_page(
            self.logs(),
            agent_id,
            after,
            through,
            limit,
            false,
            visit,
        )
        .await
    }

    async fn visit_agent_log_page_with_predecessor(
        &self,
        agent_id: &AgentId,
        after: u64,
        through: u64,
        limit: u16,
        visit: &mut (dyn FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send),
    ) -> Result<(), SandboxStoreError> {
        super::agent_log_store::visit_page(
            self.logs(),
            agent_id,
            after,
            through,
            limit,
            true,
            visit,
        )
        .await
    }

    async fn visit_agent_log_page_with_tail(
        &self,
        agent_id: &AgentId,
        after: u64,
        through: u64,
        limit: u16,
        visit: &mut (dyn FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send),
    ) -> Result<(), SandboxStoreError> {
        super::agent_log_store::visit_page(
            self.logs(),
            agent_id,
            after,
            through,
            limit,
            true,
            visit,
        )
        .await
    }

    async fn agent_log_prefix_with_tail(
        &self,
        agent: &Agent,
    ) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
        super::agent_log_reads::read_prefix_with_tail(self.logs(), agent)
            .await
            .map(Some)
    }

    async fn agent_bound_log_prefix(
        &self,
        agent: &Agent,
        binding: &layer2_core::sandbox::agent_io::CommandOutputBinding,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        super::agent_log_reads::read_bound_prefix(self.logs(), agent, binding).await
    }

    async fn agent_log_prefix(
        &self,
        agent_id: &AgentId,
        through_seq: u64,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        read_window(
            self.logs(),
            agent_id,
            Window::Prefix {
                through: through_seq,
            },
        )
        .await
    }

    async fn agent_log_transcript(
        &self,
        expected: &Agent,
    ) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
        self.read_transcript_log(expected).await
    }

    async fn agent_log_transcript_page(
        &self,
        expected: &Agent,
        request: &layer2_core::sandbox::AgentTranscriptPageRequest,
    ) -> Result<Option<layer2_core::sandbox::AgentTranscriptPage>, SandboxStoreError> {
        transcript_page(
            self.logs(),
            expected,
            request,
            CaptureMode::Snapshot,
            LEGACY_PAGES,
        )
        .await
    }

    async fn agent_log_export_page(
        &self,
        expected: &Agent,
        request: &layer2_core::sandbox::AgentTranscriptPageRequest,
    ) -> Result<Option<layer2_core::sandbox::AgentTranscriptPage>, SandboxStoreError> {
        transcript_page(
            self.logs(),
            expected,
            request,
            CaptureMode::PrivacyExport,
            LEGACY_PAGES,
        )
        .await
    }

    async fn agent_log_final_answer(
        &self,
        expected: &Agent,
        sequence: u64,
    ) -> Result<Option<layer2_core::sandbox::store::AgentLogFinalAnswer>, SandboxStoreError> {
        let mut session = snapshot_session(self.logs()).await?;
        answer::read(&AnswerReader(self.logs()), expected, sequence, &mut session).await
    }

    async fn agent_log_page_projection(
        &self,
        expected: &Agent,
        after: u64,
        limit: u16,
    ) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
        super::agent_log_segment_reads::page::read(self.logs(), expected, after, limit).await
    }

    async fn agent_log_transcript_projection(
        &self,
        expected: &Agent,
    ) -> Result<Option<layer2_core::sandbox::AgentTranscript>, SandboxStoreError> {
        let mut session = snapshot_session(self.logs()).await?;
        super::agent_log_segment_reads::projected_transcript(self.logs(), expected, &mut session)
            .await
    }

    async fn agent_log_usage(
        &self,
        expected: &Agent,
    ) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
        self.read_usage_log(expected).await
    }

    async fn agent_log_usage_projection(
        &self,
        expected: &Agent,
    ) -> Result<Option<layer2_core::sandbox::AgentUsageReading>, SandboxStoreError> {
        let mut session = snapshot_session(self.logs()).await?;
        super::agent_log_segment_reads::projected_usage(
            self.logs(),
            expected,
            &mut session,
            super::agent_log_segment_reads::legacy_usage,
        )
        .await
    }

    async fn agent_log_reply_preview(
        &self,
        agent: &Agent,
    ) -> Result<layer2_core::sandbox::AgentReplyPreview, SandboxStoreError> {
        super::agent_log_segment_reads::reply_preview::read(self.logs(), agent).await
    }
}

#[cfg(test)]
#[path = "agent_log_tests.rs"]
mod tests;
