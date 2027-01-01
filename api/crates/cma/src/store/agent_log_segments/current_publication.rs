//! Positive current-state evidence; never an admission or runtime permission.
//! An audit-only head revision may reuse an otherwise identical full-Agent witness.
use cma_core_store::{
    agent_log_reader_rules::{
        bounded_read_bytes, publication_witness_count, publication_witness_is_older,
        PublicationPosition, PublicationResultPosition,
    },
    agent_log_storage::current_publication_rows,
    current_publication_binding::current_publication_binding,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::bson;

use super::{
    capture::{self, CapturedFormat},
    collections::collection,
    corrupt,
    publication::{self, Publication},
    transaction_scope::{TransactionIdentity, TransactionScope},
    Head, PUBLICATIONS,
};
use crate::store::{agent_log_integrity::TransactionLogError, sandbox_mongo::MongoSandboxStore};

pub(super) use super::schema::PUBLICATION_HEAD_INDEX as INDEX;
const MAX_RECEIPT_BYTES: usize = 16 * 1024;

/// Constructed only from the current certified source and exactly one immutable
/// publication in the caller's transaction. Original recovery evidence, fresh
/// authorization and current domain/native checks are separate requirements.
pub(in crate::store) struct CurrentPublication {
    transaction: TransactionIdentity,
    database: String,
    agent: Agent,
    publication: Publication,
}

impl CurrentPublication {
    /// Consume only with the same current Agent/database/transaction. A later
    /// transaction, even on the same session, must capture its own proof.
    pub(in crate::store) fn require_current(
        &self,
        store: &MongoSandboxStore,
        current: &Agent,
        scope: &TransactionScope<'_>,
    ) -> Result<&Publication, SandboxStoreError> {
        scope.require(&self.transaction)?;
        if self.database != store.agents.namespace().db || self.agent != *current {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(&self.publication)
    }
}

/// Read-only and bounded by the certified active segment plus two small receipt
/// rows. No scan over lifetime publications and no missing-evidence fallback.
// formal: open — publication_witness_count and bounded_read_bytes prove the two read limits. Joining them for one row is not yet a checked rule.
pub(in crate::store) async fn capture(
    store: &MongoSandboxStore,
    current: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<CurrentPublication, TransactionLogError> {
    let source = capture::capture_transaction(store, current, scope).await?;
    if source.format() != CapturedFormat::Segmented {
        return Err(SandboxStoreError::Conflict.into());
    }
    let head = source.active_head();
    let publications = collection(store, PUBLICATIONS);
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
        if !publication_witness_count(seen)
            || bounded_read_bytes(
                0,
                bson::serialize_to_vec(&row).map_err(|_| corrupt())?.len(),
                MAX_RECEIPT_BYTES,
            )
            .is_none()
        {
            return Err(corrupt().into());
        }
        let candidate = Publication::read(row)?;
        if let Some(latest) = &receipt {
            // The second row witnesses strict ordering, even if a drifted
            // nonunique index admits two receipts for the newest head.
            if !publication_witness_is_older(latest.head_revision, candidate.head_revision) {
                return Err(corrupt().into());
            }
        } else {
            receipt = Some(candidate);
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

// formal: blocked — Bind the full witness to the certified Head and live Agent. | cross-crate call | cma-core-store proves current_publication_binding. BSON and SHA-256 supply the live incarnation and digest. | store::agent_log_segments::current_publication::tests::current_publication_refuses_receipt_and_head_mismatch
fn require_binding(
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
        || receipt.previous_seal == head.previous_seal,
        || -> Result<bool, SandboxStoreError> {
            Ok(receipt.agent_digest.as_ref() == Some(&publication::agent_digest(current)?))
        },
    )? {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
