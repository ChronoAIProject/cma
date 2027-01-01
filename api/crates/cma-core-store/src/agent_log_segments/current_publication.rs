//! Positive current-state evidence; never an admission or runtime permission.
//! An audit-only head revision may reuse an otherwise identical full-Agent witness.
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use crate::{
    agent_log_reader_rules::{PublicationPosition, PublicationResultPosition},
    agent_log_storage::{current_publication_rows, publication_admission::fingerprint},
    current_publication_binding::current_publication_binding,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::bson;

use super::{
    capture::{capture_transaction, CaptureScope},
    collection_lookup::collection,
    corrupt,
    log_store::agent_database,
    publication::{self, Publication},
    writer_reconcile::rules::optional_digest_matches,
    Head, TransactionLogError, PUBLICATIONS,
};

pub use super::schema::PUBLICATION_HEAD_INDEX as INDEX;
#[doc(hidden)]
pub mod rules;
use rules::{proof_current, witness_row_admitted, witness_source, witness_step, WitnessStep};

const MAX_RECEIPT_BYTES: usize = 16 * 1024;

/// Constructed only from the current certified source and exactly one immutable
/// publication in the caller's transaction. Original recovery evidence, fresh
/// authorization and current domain/native checks are separate requirements.
pub struct CurrentPublication<I> {
    transaction: I,
    database: String,
    agent: Agent,
    publication: Publication,
}

impl CurrentPublication<TransactionIdentity> {
    /// Consume only with the same current Agent/database/transaction. A later
    /// transaction, even on the same session, must capture its own proof.
    // formal: core — Use the proof only for the database and Agent it was captured from. | Typed Agent equality | Let the exclusive transaction compare its own identity first. | agent_log_segments::current_publication::rules::proof_current
    pub fn require_current<A, P>(
        &self,
        store: AgentLogs<'_, A, P>,
        current: &Agent,
        scope: &impl CaptureScope<Identity = TransactionIdentity>,
    ) -> Result<&Publication, SandboxStoreError> {
        scope.require(&self.transaction)?;
        if !proof_current(
            (&self.database, &store.agents.namespace().db),
            (&self.agent, current),
            <Agent as PartialEq>::eq,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(&self.publication)
    }
}

/// Read-only and bounded by the certified active segment plus two small receipt
/// rows. No scan over lifetime publications and no missing-evidence fallback.
// formal: core — Take the newest receipt of the certified head, with one older witness of its order. | BSON and MongoDB driver | Capture the source first, bound every row before it is decoded and read on the same transaction. Also decided by agent_log_segments::current_publication::rules::witness_source, agent_log_segments::current_publication::rules::witness_row_admitted. | agent_log_segments::current_publication::rules::witness_step
pub async fn capture<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Result<CurrentPublication<TransactionIdentity>, TransactionLogError> {
    let source = capture_transaction(store, current, scope).await?;
    if !witness_source(source.format()) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let head = source.active_head();
    let publications = collection(store.segments, PUBLICATIONS, || agent_database(store));
    let mut rows = current_publication_rows(
        &publications,
        current.id.as_str(),
        &head.incarnation,
        head.revision,
        INDEX,
    )
    .session(scope.session())
    .await
    .map_err(TransactionLogError::Driver)?;
    let mut receipt: Option<Publication> = None;
    let mut seen = 0;
    while let Some(row) = rows.next(scope.session()).await {
        let row = row.map_err(TransactionLogError::Driver)?;
        seen += 1;
        let bytes = bson::serialize_to_vec(&row).map_err(|_| corrupt())?.len();
        if !witness_row_admitted(seen, bytes, MAX_RECEIPT_BYTES) {
            return Err(corrupt().into());
        }
        let candidate = Publication::read(row)?;
        // The second row witnesses strict ordering, even if a drifted
        // nonunique index admits two receipts for the newest head.
        let newest = receipt.as_ref().map(|latest| latest.head_revision);
        match witness_step(newest, candidate.head_revision) {
            WitnessStep::Newest => receipt = Some(candidate),
            WitnessStep::Older => {}
            WitnessStep::Refuse => return Err(corrupt().into()),
        }
    }

    let publication = receipt.ok_or_else(|| {
        SandboxStoreError::Unavailable("current Agent publication witness is unavailable".into())
    })?;
    require_binding(current, head, &publication)?;
    Ok(CurrentPublication {
        transaction: scope.identity(),
        database: store.agents.namespace().db,
        agent: current.clone(),
        publication,
    })
}

// formal: core — Bind the receipt to the certified head and the whole current Agent. | BSON and SHA-2 | Compare the position before the seal, and digest the Agent only for a matching one. | current_publication_binding::current_publication_binding
pub fn require_binding(
    current: &Agent,
    head: &Head,
    receipt: &Publication,
) -> Result<(), SandboxStoreError> {
    receipt.validate()?;
    head.validate()?;
    if !current_publication_binding(
        receipt.format_version,
        &PublicationPosition {
            agent: &receipt.agent_id,
            incarnation: &receipt.incarnation,
            head_revision: receipt.head_revision,
            last_seq: receipt.last_seq,
            active_ordinal: receipt.active_ordinal,
        },
        &PublicationPosition {
            agent: &head.agent_id,
            incarnation: &head.incarnation,
            head_revision: head.revision,
            last_seq: head.last_seq,
            active_ordinal: head.active_ordinal,
        },
        PublicationResultPosition {
            revision: u64::try_from(receipt.result_revision).ok(),
            last_seq: u64::try_from(receipt.last_seq).ok(),
        },
        (
            current.id.as_str(),
            current.revision,
            current.conversation.last_seq,
        ),
        || super::incarnation(current),
        || {
            optional_digest_matches(
                &receipt.previous_seal.as_ref().map(fingerprint),
                &head.previous_seal.as_ref().map(fingerprint),
            )
        },
        || -> Result<bool, SandboxStoreError> {
            Ok(optional_digest_matches(
                &receipt.agent_digest.as_ref().map(fingerprint),
                &Some(fingerprint(&publication::agent_digest(current)?)),
            ))
        },
    )? {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}
