//! The log of an Agent that an admission takes over. One bounded proof serves its selection and its publication.
use cma_kit_mongo::signed;
use layer2_core::sandbox::{
    store::{AgentAdmission, SandboxStoreError},
    Agent, AgentLogCheckpoint, AgentLogEntry,
};
use mongodb::bson::{doc, Document, RawDocumentBuf};

use super::{binding_id, classify_log_insert};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_admission_errors::ApplyError,
    agent_log_segments::{
        capture::{capture_transaction, points_transaction, CapturedLog},
        event_views::owner_text,
        log_store::AgentLogs,
        publication::{request_digest, result_digest, PublicationIdentity},
        read_format,
        read_observation::ReadPort,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::{publish_captured, AggregateUpdate, PublicationInput, Recorded},
        writer_plan::AppendCapacity,
    },
    agent_log_storage::{
        complete_scan::{complete, CompleteScanOptions, IntegrityFailurePolicy},
        legacy_append::{audit_checkpoint, integrity_document, prepare_append},
        legacy_proof::rules::reads_legacy,
        scan_telemetry::ScanCaller,
        summary::LogSummary,
        INTEGRITY_FIELD,
    },
    sandbox_storage::agent_records::agent_replacement_fields,
};

#[doc(hidden)]
pub mod rules;
use rules::{legacy_reuse, owner_wrote, LegacyReuse};

/// The proved log of one Agent, bound to the transaction that has read it.
pub struct History {
    pub initial: AgentLogEntry,
    /// Whether the owner has already written to this Agent.
    pub has_input: bool,
    source: Source,
}

enum Source {
    Legacy(Box<LegacyLog>),
    Segmented(Box<CapturedLog<TransactionIdentity>>),
}

struct LegacyLog {
    summary: LogSummary,
    semantic: AgentLogCheckpoint,
}

/// The change of a reused Agent with the entries that it adds to the log.
#[derive(Clone, Copy)]
pub struct ReusedAgent<'a> {
    pub admission: &'a AgentAdmission,
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub logs: &'a [AgentLogEntry],
}

impl History {
    // formal: core — Read the log of an Agent in its stored format. | BSON Agent row and MongoDB driver | Capture a segmented log in this transaction, and scan every other one completely. | agent_log_storage::legacy_proof::rules::reads_legacy
    pub async fn read<A: Sync, P: ReadPort>(
        store: AgentLogs<'_, A, P>,
        agent: &Agent,
        row: &Document,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Self, ApplyError> {
        if reads_legacy(read_format(row)?.as_ref()) {
            Self::scan(store, agent, scope).await
        } else {
            Self::capture(store, agent, scope).await
        }
    }

    // formal: blocked — Capture a segmented log with its first entry. | MongoDB driver | No choice here. A log without its first entry is not found, and the captured projection tells whether the owner has written. | agent_reuse_history::a_segmented_log_is_captured_with_its_first_entry
    async fn capture<A: Sync, P: ReadPort>(
        store: AgentLogs<'_, A, P>,
        agent: &Agent,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Self, ApplyError> {
        let source = capture_transaction(store, agent, scope).await?;
        let initial = points_transaction(store, &source, &[1], scope)
            .await?
            .pop()
            .ok_or(SandboxStoreError::NotFound)?;
        Ok(Self {
            initial,
            has_input: source.projection().has_owner_input,
            source: Source::Segmented(Box::new(source)),
        })
    }

    // formal: core — Scan a complete log and keep its proof. | The complete scan of the application and MongoDB driver | A damaged log is quarantined by the scan. Audit the checkpoint before the first entry is taken, and read the owner messages from every entry. | agent_admission::reuse_history::rules::owner_wrote
    async fn scan<A: Sync, P: ReadPort>(
        store: AgentLogs<'_, A, P>,
        agent: &Agent,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Self, ApplyError> {
        let mut entries = Vec::new();
        let summary = complete(
            store,
            ScanCaller::CommandAdmission,
            &agent.id,
            agent.conversation.last_seq,
            scope.session(),
            CompleteScanOptions {
                snapshot: false,
                failure_policy: IntegrityFailurePolicy::Quarantine,
            },
            |entry| {
                entries.push(entry);
                Ok(())
            },
        )
        .await?;
        let semantic = audit_checkpoint(store, agent, &entries, scope.session()).await?;
        let owner_messages: Vec<_> = entries
            .iter()
            .map(|entry| owner_text(&entry.kind).is_some())
            .collect();
        Ok(Self {
            initial: entries
                .into_iter()
                .next()
                .ok_or(SandboxStoreError::NotFound)?,
            has_input: owner_wrote(&owner_messages),
            source: Source::Legacy(Box::new(LegacyLog { summary, semantic })),
        })
    }

    // formal: blocked — Publish the change of a reused Agent in the format of its log. | MongoDB driver | No choice here. The Agent must still have the read revision and log head, without a history seal and without a cleanup. Only a segmented log returns a publication. | agent_reuse_history::a_reuse_is_published_only_on_the_read_agent
    pub async fn publish<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        reuse: ReusedAgent<'_>,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Option<Recorded>, ApplyError> {
        let filter = unchanged(reuse.current)?;
        match &self.source {
            Source::Segmented(source) => {
                publish_segmented(store, source, reuse, filter, scope).await
            }
            Source::Legacy(log) => publish_legacy(store, log, reuse, filter, scope).await,
        }
    }
}

// formal: blocked — Select the Agent at its read revision and log head. | BSON document builder and Kit integer conversion | Neither a history seal nor a cleanup may have started. A number above Int64 is damage. | agent_reuse_history::a_reuse_is_published_only_on_the_read_agent
fn unchanged(current: &Agent) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "_id": current.id.as_str(),
        "channel_history_seal": {"$exists": false},
        "channel_reuse_cleanup_admission": {"$exists": false},
        "revision": stored(current.revision, "Agent revision")?,
        "last_seq": stored(current.conversation.last_seq, "Agent log sequence")?,
    })
}

// formal: no decision — Report a number that MongoDB cannot store as damage.
fn stored(value: u64, field: &'static str) -> Result<i64, SandboxStoreError> {
    signed(value, field).map_err(SandboxStoreError::Corrupt)
}

/// Admission carries a durable creation key and event time before the transaction retry loop.
/// Equal prompts with other keys stay distinct.
// formal: blocked — Name the publication of a reuse by its request. | JSON and SHA-2 digests | No choice here. The key names the binding, the fingerprint the request, and the time is the one of the request. The aggregate refusal is checked by agent_reuse_history::segmented_reuse_preserves_the_independent_inputs_and_stops_on_refusal. | agent_reuse_history::a_segmented_reuse_names_its_request
async fn publish_segmented<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    source: &CapturedLog<TransactionIdentity>,
    reuse: ReusedAgent<'_>,
    filter: Document,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<Recorded>, ApplyError> {
    let ReusedAgent {
        admission,
        current,
        next,
        logs,
    } = reuse;
    let operation = PublicationIdentity {
        key: format!("reuse:{}", binding_id(admission)?),
        fingerprint: request_digest(&admission.fingerprint()?)?,
        appended_at: admission.event_at.clone(),
    };
    let input = PublicationInput {
        operation: &operation,
        current,
        next,
        logs,
        capacity: AppendCapacity::Normal,
        result_digest: result_digest(&(next, logs, admission.fingerprint()?))?,
    };
    let aggregate = AggregateUpdate {
        filter,
        fields: agent_replacement_fields(next)?,
    };
    Ok(Some(
        publish_captured(store, scope, source, input, aggregate).await?,
    ))
}

// formal: core — Record a reuse in a log without segments, and require that the Agent was still the read one. | BSON and MongoDB driver | Insert the new entries before the Agent is replaced, in the same transaction. Also decided by agent_access_requests::worker_rules::exactly_one_match. | agent_admission::reuse_history::rules::legacy_reuse
async fn publish_legacy<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    log: &LegacyLog,
    reuse: ReusedAgent<'_>,
    filter: Document,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<Recorded>, ApplyError> {
    let ReusedAgent { next, logs, .. } = reuse;
    let LegacyLog { summary, semantic } = log;
    let mut fields = agent_replacement_fields(next)?;
    match legacy_reuse(logs.len()) {
        LegacyReuse::Prove => {
            let proof = integrity_document(next, summary, next.revision, semantic.clone())?;
            fields = doc! {INTEGRITY_FIELD: proof};
        }
        LegacyReuse::Append => {
            let prepared = prepare_append(
                next,
                summary,
                logs,
                next.revision,
                semantic.after_append(logs, next)?,
                AppendCapacity::Normal,
            )?;
            fields.insert(INTEGRITY_FIELD, prepared.integrity);
            let head = stored(next.conversation.last_seq, "Agent log sequence")?;
            fields.insert("last_seq", head);
            store
                .agent_log
                .clone_with_type::<RawDocumentBuf>()
                .insert_many(&prepared.documents)
                .session(scope.session())
                .await
                .map_err(classify_log_insert)?;
        }
    }
    let written = scope
        .update_one(store.agents, filter, doc! {"$set": fields})
        .await
        .map_err(ApplyError::Driver)?;
    if exactly_one_match(written.matched_count) {
        Ok(None)
    } else {
        Err(SandboxStoreError::Conflict.into())
    }
}
