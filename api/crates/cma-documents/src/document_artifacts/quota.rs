//! Reservations outlive uncertain object writes and metadata commits.
use super::{digest, DocumentError, DocumentSourceFence};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub const OWNER_DOCUMENT_LIMIT: u64 = 100;
pub const OWNER_DOCUMENT_BYTES: u64 = 1024 * 1024 * 1024;
// Failed writes with tiny bodies must not create an unbounded accounting ledger.
pub const OWNER_DOCUMENT_OBJECT_LIMIT: u64 = 32_768;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentReclaimState {
    Pending,
    Released,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentQuotaSnapshot {
    Disabled,
    NotReady,
    Ready {
        usage: [u64; 3],
        limits: [u64; 3],
        reclaim_state: Option<DocumentReclaimState>,
    },
}

pub use crate::rules::DocumentQuotaRefusal;

pub use crate::rules::DocumentSourceReservation;

impl DocumentSourceReservation {
    // formal: core — Pass the actual reservation fields and byte count to checked_source. | rules::checked_source
    pub fn validate(&self) -> Result<(), DocumentError> {
        crate::rules::checked_source(self)
    }

    // formal: no decision — Format the owner, document and digest in storage order.
    pub fn object_key(&self) -> String {
        format!(
            "documents/{}/{}/{}.md",
            self.owner_hash, self.document_id, self.sha256
        )
    }

    // formal: no decision — Construct the supplied ports and their initial settings.
    pub(super) fn new(owner: &str, id: &str, bytes: &[u8]) -> Self {
        Self {
            owner_hash: digest(owner.as_bytes()),
            document_id: id.to_owned(),
            sha256: digest(bytes),
            bytes: bytes.len() as u64,
        }
    }
}

// formal: core — Check all 64 lowercase hexadecimal bytes. | rules::digest_bytes
pub fn valid_digest(value: &str) -> bool {
    crate::rules::digest_bytes(value.as_bytes())
}

#[async_trait::async_trait]
pub trait DocumentQuotaStore: Send + Sync {
    // formal: no decision — Return the fixed disabled snapshot for the default quota port.
    async fn snapshot(
        &self,
        _owner: &crate::SubjectId,
        _deletion: Option<&super::DocumentTombstone>,
    ) -> Result<DocumentQuotaSnapshot, DocumentError> {
        Ok(DocumentQuotaSnapshot::Disabled)
    }

    /// Atomically reserve a document slot and immutable object bytes. Exact
    /// object retries are free; timeouts/cancellation never release reservations.
    async fn reserve(&self, source: &DocumentSourceReservation) -> Result<(), DocumentError>;

    // formal: no decision — Forward the reservation and return an absent fence after success.
    async fn reserve_source(
        &self,
        source: &DocumentSourceReservation,
    ) -> Result<Option<DocumentSourceFence>, DocumentError> {
        self.reserve(source).await?;
        Ok(None)
    }
}

impl super::DocumentService {
    // formal: blocked — DocumentStore::tombstone and DocumentQuotaStore::snapshot supply current state. SHA-256 supplies the caller owner fingerprint; quota_tombstone binds it to the requested receipt ID and recorded owner. quota_receipt_request, quota_receipt and quota_port govern lookup and the disabled snapshot. deletion_available checks whether deletion may be advertised.
    pub async fn quota(
        &self,
        caller: &crate::Caller,
        deleted_document_id: Option<&str>,
    ) -> Result<(DocumentQuotaSnapshot, bool), DocumentError> {
        super::service::principal(caller)?;
        self.require_account_available(&caller.subject).await?;
        let deletion = if let Some(id) = crate::rules::quota_receipt_request(deleted_document_id)? {
            let deletion = crate::rules::required_tombstone(self.store.tombstone(id).await?)?;
            deletion.validate()?;
            crate::rules::quota_tombstone(
                &deletion.receipt.id,
                &deletion.owner_hash,
                id,
                &digest(caller.subject.as_str().as_bytes()),
            )?;
            Some(deletion)
        } else {
            None
        };
        let snapshot = match crate::rules::quota_port(self.quota.as_deref()) {
            Ok(quota) => quota.snapshot(&caller.subject, deletion.as_ref()).await?,
            Err(disabled) => disabled,
        };
        let deletion_available = crate::rules::deletion_available(
            self.deletion_enabled,
            matches!(snapshot, DocumentQuotaSnapshot::Ready { .. }),
        );
        Ok((snapshot, deletion_available))
    }
}
