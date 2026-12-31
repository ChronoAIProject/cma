//! Deterministic stores for document tests.
use super::*;
use crate::rules::memory::{
    memory_blob_position, memory_blob_read, memory_blob_removal, memory_blob_write,
    memory_document_version, memory_listing_position, memory_listing_scope,
    memory_literal_contains, memory_new_document, memory_recipient_registered,
    memory_tombstone_owner,
};
use cma_types::{PublicIdentity, StoreError, SubjectId};
use std::{collections::BTreeMap, sync::Arc};

struct Recipients(Vec<String>);

/// Explicit registered subjects for document sharing fixtures.
// formal: no decision — Collect the supplied test subjects into the in-memory recipient port.
pub fn recipient_directory(subjects: &[&str]) -> Arc<dyn DocumentRecipientDirectory> {
    Arc::new(Recipients(
        subjects.iter().map(|s| (*s).to_owned()).collect(),
    ))
}

#[async_trait::async_trait]
impl DocumentRecipientDirectory for Recipients {
    // formal: blocked — The async directory port returns a synthetic display map. memory_recipient_registered checks each actual subject before it is included.
    async fn display_names(
        &self,
        subjects: &[SubjectId],
    ) -> Result<BTreeMap<String, String>, StoreError> {
        Ok(subjects
            .iter()
            .filter(|id| memory_recipient_registered(&self.0, id.as_str()))
            .map(|id| (id.to_string(), format!("Name {id}")))
            .collect())
    }

    // formal: blocked — The async directory port returns a synthetic identity only after memory_recipient_registered checks the requested subject.
    async fn exact_user(&self, subject: &SubjectId) -> Result<Option<PublicIdentity>, StoreError> {
        Ok(
            memory_recipient_registered(&self.0, subject.as_str()).then(|| PublicIdentity {
                subject: subject.clone(),
                display_name: Some(format!("Name {subject}")),
                avatar_url: None,
            }),
        )
    }

    // formal: blocked — The async directory port projects the matching identities in registration order. memory_literal_contains checks each original identity against the literal query.
    async fn share_recipients(&self, query: &str) -> Result<Vec<PublicIdentity>, StoreError> {
        let mut matches = Vec::new();
        for subject in &self.0 {
            if memory_literal_contains(subject.as_str().as_bytes(), query.as_bytes()) {
                matches.push(PublicIdentity {
                    subject: SubjectId::new(subject.as_str()),
                    display_name: Some(format!("Name {subject}")),
                    avatar_url: None,
                });
            }
        }
        Ok(matches)
    }
}
use tokio::sync::Mutex;

#[derive(Default)]
pub struct MemoryDocuments(
    pub Mutex<BTreeMap<String, StoredDocument>>,
    Mutex<BTreeMap<String, (DocumentTombstone, StoredDocument)>>,
);
#[async_trait::async_trait]
impl DocumentStore for MemoryDocuments {
    // formal: blocked — The document map mutex supplies the exact keyed observation for the async port.
    async fn get(&self, id: &str) -> Result<Option<StoredDocument>, DocumentError> {
        Ok(self.0.lock().await.get(id).cloned())
    }
    // formal: blocked — The tombstone map mutex supplies the exact keyed observation. Return its receipt and leave the audit row in place.
    async fn tombstone(&self, id: &str) -> Result<Option<DocumentTombstone>, DocumentError> {
        Ok(self
            .1
            .lock()
            .await
            .get(id)
            .map(|(tombstone, _)| tombstone.clone()))
    }
    // formal: blocked — The two mutexes guard the original document and tombstone maps. memory_tombstone_owner and memory_document_version check the exact owner, observed row and revision before transfer.
    async fn delete(
        &self,
        owner: &str,
        tombstone: &DocumentTombstone,
    ) -> Result<bool, DocumentError> {
        tombstone.validate()?;
        let mut rows = self.0.lock().await;
        let mut deleted = self.1.lock().await;
        memory_tombstone_owner(&tombstone.owner_hash, &digest(owner.as_bytes()))?;
        let id = &tombstone.receipt.id;
        let current = rows
            .get(id)
            .map(|row| (row.metadata.owner_subject.as_str(), row.metadata.revision));
        if !memory_document_version(current, owner, tombstone.expected_revision) {
            return Ok(false);
        }
        let audit = rows.remove(id).ok_or(DocumentError::Corrupt)?;
        deleted.insert(id.clone(), (tombstone.clone(), audit));
        Ok(true)
    }
    // formal: blocked — Observe key occupancy under the original mutexes. memory_new_document refuses both live and deleted document IDs.
    async fn insert(&self, record: &StoredDocument) -> Result<bool, DocumentError> {
        let mut rows = self.0.lock().await;
        let live = rows.contains_key(&record.metadata.id);
        let deleted = !live && self.1.lock().await.contains_key(&record.metadata.id);
        if !memory_new_document(live, deleted) {
            return Ok(false);
        }
        rows.insert(record.metadata.id.clone(), record.clone());
        Ok(true)
    }
    // formal: blocked — The document map mutex supplies and protects the matching row. memory_document_version checks its actual owner and revision before replacement.
    async fn compare_exchange(
        &self,
        expected: u64,
        record: &StoredDocument,
    ) -> Result<bool, DocumentError> {
        let mut rows = self.0.lock().await;
        let current = rows
            .get(&record.metadata.id)
            .map(|row| (row.metadata.owner_subject.as_str(), row.metadata.revision));
        if !memory_document_version(current, &record.metadata.owner_subject, expected) {
            return Ok(false);
        }
        rows.insert(record.metadata.id.clone(), record.clone());
        Ok(true)
    }
    // formal: blocked — The lock supplies the existing key order and str::to_lowercase supplies the normalized query. memory_listing_scope and memory_listing_position select only visible rows beyond the cursor with a matching title.
    async fn list(
        &self,
        subject: &str,
        query: &DocumentQuery,
    ) -> Result<Vec<DocumentListing>, DocumentError> {
        query.validate()?;
        let search = query.q.as_deref().map(str::to_lowercase);
        let cursor = query.cursor.as_deref().map(str::as_bytes);
        Ok(self
            .0
            .lock()
            .await
            .values()
            .filter(|r| {
                let included = memory_listing_scope(
                    &r.metadata.owner_subject,
                    &r.shares,
                    subject,
                    query.scope.as_deref(),
                );
                included
                    && memory_listing_position(
                        r.metadata.id.as_bytes(),
                        r.title_search.as_bytes(),
                        cursor,
                        search.as_deref().map(str::as_bytes),
                    )
            })
            .take(query.limit() + 1)
            .map(|r| DocumentListing {
                metadata: r.metadata.clone(),
                shares: r.shares.clone(),
            })
            .collect())
    }
}
#[derive(Default)]
pub struct MemoryDocumentBlobs(pub Mutex<BTreeMap<String, Vec<u8>>>);
#[async_trait::async_trait]
impl DocumentBlobStore for MemoryDocumentBlobs {
    // formal: blocked — The blob map mutex supplies the actual stored bytes. memory_blob_write refuses replacements that change the existing bytes.
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), DocumentError> {
        let mut rows = self.0.lock().await;
        memory_blob_write(rows.get(key).map(Vec::as_slice), &bytes)?;
        rows.insert(key.into(), bytes);
        Ok(())
    }
    // formal: blocked — The blob map mutex supplies the exact key result. memory_blob_read preserves the value or reports Unavailable.
    async fn get(&self, key: &str) -> Result<Vec<u8>, DocumentError> {
        memory_blob_read(self.0.lock().await.get(key).cloned())
    }
}

#[async_trait::async_trait]
impl DocumentBlobMaintenance for MemoryDocumentBlobs {
    // formal: blocked — The blob map mutex supplies the removal outcome. document_path checks the exact object key and memory_blob_removal distinguishes deletion from absence.
    async fn delete(&self, key: &str) -> Result<BlobDeletion, BlobMaintenanceError> {
        if !crate::rules::document_path(key.as_bytes(), false) {
            return Err(DocumentError::Invalid.into());
        }
        Ok(memory_blob_removal(self.0.lock().await.remove(key)))
    }
    // formal: blocked — The lock supplies the original ordered blob keys. maintenance_listing_request validates the prefix and cursor, memory_blob_position selects eligible keys and bucket_cursor chooses the last retained key.
    async fn list(
        &self,
        prefix: &str,
        cursor: Option<&str>,
    ) -> Result<BlobPage, BlobMaintenanceError> {
        crate::rules::maintenance_listing_request(true, prefix.as_bytes(), cursor.map(str::len))?;
        let rows = self.0.lock().await;
        let mut keys = rows
            .keys()
            .filter(|key| {
                memory_blob_position(key.as_bytes(), prefix.as_bytes(), cursor.map(str::as_bytes))
            })
            .take(MAX_BLOB_PAGE_KEYS + 1)
            .cloned()
            .collect::<Vec<_>>();
        let next = crate::rules::bucket_cursor(&keys).map(str::to_owned);
        keys.truncate(MAX_BLOB_PAGE_KEYS);
        Ok(BlobPage { keys, next })
    }
    // formal: no decision — Return the configured deletion capability.
    fn deletion_supported(&self) -> bool {
        true
    }
}
