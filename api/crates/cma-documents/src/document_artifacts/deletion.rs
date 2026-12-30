//! Owner-authorized logical deletion retains a compact, immutable receipt.
use super::{service::*, *};
use crate::Caller;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentDeletionReceipt {
    pub id: String,
    pub revision: u64,
    pub deleted_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentTombstone {
    pub owner_hash: String,
    pub request_hash: String,
    pub expected_revision: u64,
    pub receipt: DocumentDeletionReceipt,
}

impl DocumentTombstone {
    // formal: blocked — cma_types::seconds_from_rfc3339 supplies timestamp validity to validate_tombstone, which checks the exact receipt fields.
    pub fn validate(&self) -> Result<(), DocumentError> {
        crate::rules::validate_tombstone(
            self.receipt.id.as_bytes(),
            self.owner_hash.as_bytes(),
            self.request_hash.as_bytes(),
            self.expected_revision,
            self.receipt.revision,
            crate::seconds_from_rfc3339(&self.receipt.deleted_at).is_some(),
        )
    }

    // formal: blocked — serde_json::to_vec in fingerprint and Sha256::digest supply the request and owner values to deletion_replay after receipt validation.
    fn replay(
        &self,
        owner: &str,
        key: &str,
        revision: u64,
    ) -> Result<DocumentDeletionReceipt, DocumentError> {
        self.validate()?;
        crate::rules::deletion_replay(
            &self.owner_hash,
            &digest(owner.as_bytes()),
            &self.request_hash,
            &types::fingerprint(&(owner, "delete", key))?,
            self.expected_revision,
            revision,
            self.receipt.clone(),
        )
    }
}

impl DocumentService {
    // formal: no decision — Set the supplied deletion gate before publication.
    pub fn with_deletion_enabled(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("document deletion is configured before sharing")
            .deletion_enabled = enabled;
        self
    }

    // formal: blocked — The DocumentStore::tombstone and DocumentStore::delete futures supply the replay and revision-fenced outcomes. deletion_id validates the requested ID. delete_admission and deletion_revision decide the new-delete path. deletion_owner_read reserves the extra lookup for NotFound. delete_outcome and lost_delete distinguish an applied delete, replay and a missing receipt.
    pub async fn delete(
        &self,
        caller: &Caller,
        id: &str,
        key: &str,
        expected_revision: u64,
    ) -> Result<DocumentDeletionReceipt, DocumentError> {
        principal(caller)?;
        operation_key(key)?;
        self.require_account_available(&caller.subject).await?;
        crate::rules::deletion_id(id.as_bytes())?;
        let owner = caller.subject.as_str();
        let existing = self.store.tombstone(id).await?;
        if let Some(tombstone) = crate::rules::delete_admission(existing, self.deletion_enabled)? {
            return tombstone.replay(owner, key, expected_revision);
        }
        let record = match crate::rules::deletion_owner_read(self.owner(caller, id).await)? {
            Some(record) => record,
            None => {
                let tombstone = crate::rules::required_tombstone(self.store.tombstone(id).await?)?;
                return tombstone.replay(owner, key, expected_revision);
            }
        };
        let revision =
            crate::rules::deletion_revision(record.metadata.revision, expected_revision)?;
        let tombstone = DocumentTombstone {
            owner_hash: digest(owner.as_bytes()),
            request_hash: types::fingerprint(&(owner, "delete", key))?,
            expected_revision,
            receipt: DocumentDeletionReceipt {
                id: id.to_owned(),
                revision,
                deleted_at: crate::now_rfc3339(),
            },
        };
        tombstone.validate()?;
        let outcome = self.store.delete(owner, &tombstone).await;
        if let Some(receipt) = crate::rules::delete_outcome(outcome, tombstone.receipt)? {
            return Ok(receipt);
        }
        crate::rules::lost_delete(self.store.tombstone(id).await)?.replay(
            owner,
            key,
            expected_revision,
        )
    }
}
