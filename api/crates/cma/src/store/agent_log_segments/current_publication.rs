//! Positive current-state evidence; never an admission or runtime permission.
//! An audit-only head revision may reuse an otherwise identical full-Agent witness.
use cma_core_store::agent_log_storage::publication_readback::{
    read_current_publication, CurrentPublicationReadError,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};

use super::{
    capture::{self, CapturedFormat},
    collections::collection,
    publication::Publication,
    transaction_scope::{TransactionIdentity, TransactionScope},
    PUBLICATIONS,
};
use crate::store::{agent_log_integrity::TransactionLogError, sandbox_mongo::MongoSandboxStore};

pub(super) use super::schema::PUBLICATION_HEAD_INDEX as INDEX;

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
pub(in crate::store) async fn capture(
    store: &MongoSandboxStore,
    current: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<CurrentPublication, TransactionLogError> {
    let source = capture::capture_transaction(store, current, scope).await?;
    if source.format() != CapturedFormat::Segmented {
        return Err(SandboxStoreError::Conflict.into());
    }
    let publications = collection(store, PUBLICATIONS);
    let publication = read_current_publication(
        &publications,
        current,
        source.active_head(),
        INDEX,
        scope.session(),
    )
    .await
    .map_err(|error| match error {
        CurrentPublicationReadError::Domain(error) => TransactionLogError::Domain(error),
        CurrentPublicationReadError::Driver(error) => TransactionLogError::Driver(error),
    })?;
    Ok(CurrentPublication {
        transaction: scope.identity(),
        database: store.agents.namespace().db,
        agent: current.clone(),
        publication,
    })
}

#[cfg(test)]
mod tests;
