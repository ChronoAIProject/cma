use super::MongoDocumentHooks;
use crate::document_artifacts::*;
use crate::rules::mongo_records::{document_envelope_values, DocumentEnvelopeScalars};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    Collection, Database, IndexModel,
};
use std::sync::Arc;

pub const COLLECTION: &str = "cma_document_artifacts";
#[derive(Clone)]
pub struct MongoDocumentStore {
    pub(super) hooks: Arc<dyn MongoDocumentHooks>,
    pub(super) rows: Collection<Document>,
    generation_writes: bool,
    storage_namespace: Option<String>,
    source_commits: bool,
}
impl MongoDocumentStore {
    // formal: no decision — Construct the quota view using the same Mongo database, transaction hooks and supplied configuration.
    pub fn quota(&self, enabled: bool) -> super::MongoDocumentQuotaStore {
        super::MongoDocumentQuotaStore::new(
            &self
                .rows
                .client()
                .database(self.rows.namespace().db.as_str()),
            enabled,
            self.hooks.clone(),
        )
        .with_required_baseline(self.source_commits)
        .with_generation_writes(self.generation_writes)
        .with_storage_namespace(self.storage_namespace.clone())
    }
    // formal: no decision — Set the source commit option on a clone of the store.
    pub fn with_source_commits(&self, enabled: bool) -> Self {
        Self {
            source_commits: enabled,
            ..self.clone()
        }
    }
    // formal: no decision — Set the generation-write option.
    pub fn with_generation_writes(mut self, enabled: bool) -> Self {
        self.generation_writes = enabled;
        self
    }
    // formal: no decision — Set the configured storage namespace.
    pub fn with_storage_namespace(mut self, namespace: Option<String>) -> Self {
        self.storage_namespace = namespace;
        self
    }
    // formal: no decision — Borrow the configured namespace.
    pub(super) fn configured_namespace(&self) -> Option<&str> {
        self.storage_namespace.as_deref()
    }
    // formal: no decision — Construct the supplied ports and their initial settings.
    pub fn new(database: Database, hooks: Arc<dyn MongoDocumentHooks>) -> Self {
        Self {
            hooks,
            source_commits: false,
            generation_writes: false,
            storage_namespace: None,
            rows: database.collection_with_options(
                COLLECTION,
                mongodb::options::CollectionOptions::builder()
                    .read_concern(mongodb::options::ReadConcern::majority())
                    .write_concern(mongodb::options::WriteConcern::majority())
                    .build(),
            ),
        }
    }
    // formal: no decision — Query the existing reclamation readiness check.
    pub async fn reclamation_prepared(&self, namespace: String) -> Result<bool, DocumentError> {
        super::reclamation_store::ReclamationStore::new(self.clone(), namespace)
            .ready()
            .await
    }

    // formal: no decision — Forward preparation to the reclamation store.
    pub async fn prepare_reclamation(&self, namespace: String) -> Result<(), DocumentError> {
        super::reclamation_store::ReclamationStore::new(self.clone(), namespace)
            .enable_generations()
            .await
    }

    // formal: no decision — Forward index registration to the reclamation store.
    pub async fn prepare_reclamation_indexes(&self) -> Result<(), DocumentError> {
        super::reclamation_store::ReclamationStore::new(self.clone(), String::new())
            .ensure_indexes()
            .await
    }

    // formal: blocked — MongoDocumentHooks::startup_indexes performs each MongoDB index registration and returns its driver result.
    pub async fn ensure_indexes(&self) -> Result<(), DocumentError> {
        for keys in [
            doc! {"owner_subject": 1, "_id": 1},
            doc! {"audit_owner_subject": 1, "_id": 1},
            doc! {"recipient_subjects": 1, "_id": 1},
        ] {
            self.hooks
                .startup_indexes(&self.rows, vec![IndexModel::builder().keys(keys).build()])
                .await
                .map_err(|_| DocumentError::Unavailable)?;
        }
        Ok(())
    }
}
#[async_trait::async_trait]
impl DocumentStore for MongoDocumentStore {
    // formal: blocked — MongoDB find_one and the tombstone BSON decoder supply the row and its classification. live_document_row requires the tombstone to be absent before decoding the live document.
    async fn get(&self, id: &str) -> Result<Option<StoredDocument>, DocumentError> {
        let value = self
            .rows
            .find_one(doc! {"_id": id})
            .await
            .map_err(|_| DocumentError::Unavailable)?;
        let Some(row) = value.as_ref() else {
            return Ok(None);
        };
        if !crate::rules::live_document_row(super::deletion::decode(row))? {
            return Ok(None);
        }
        decode(row).map(Some)
    }
    // formal: no decision — Forward the document ID to the deletion adapter.
    async fn tombstone(&self, id: &str) -> Result<Option<DocumentTombstone>, DocumentError> {
        super::deletion::tombstone(self, id).await
    }
    // formal: blocked — MongoDB ClientSession applies the deletion after require_delete_transaction checks the observed rollout flag.
    async fn delete(
        &self,
        owner: &str,
        tombstone: &DocumentTombstone,
    ) -> Result<bool, DocumentError> {
        crate::rules::require_delete_transaction(self.source_commits)?;
        super::deletion::delete(self, owner, tombstone).await
    }
    // formal: blocked — MongoDB Collection::insert_one supplies the write result and WriteFailure::WriteError supplies its code. document_insert decides success, clean duplicate or refusal.
    async fn insert(&self, record: &StoredDocument) -> Result<bool, DocumentError> {
        let write = self.rows.insert_one(encode(record)?).await;
        crate::rules::document_insert(write.map(|_| ()).map_err(
            |error| match error.kind.as_ref() {
                mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(
                    write,
                )) => Some(write.code),
                _ => None,
            },
        ))
    }
    // formal: blocked — MongoDB Collection::insert_one and the source_commit::publish transaction implement the two effects. uses_source_transaction routes the observed flag and the admitted source fence.
    async fn insert_source(
        &self,
        record: &StoredDocument,
        source: &DocumentSourceWrite,
    ) -> Result<bool, DocumentError> {
        if !crate::rules::uses_source_transaction(self.source_commits, source) {
            return self.insert(record).await;
        }
        super::source_commit::publish(self, record, source, None).await
    }
    // formal: blocked — MongoDB Collection::replace_one returns matched_count. document_replace requires exactly one match after replacement checks the revision progression. document_cas binds the exact owner, ID and expected revision selector.
    async fn compare_exchange(
        &self,
        expected: u64,
        record: &StoredDocument,
    ) -> Result<bool, DocumentError> {
        let expected = crate::rules::mongo_records::bson_revision(expected)?;
        crate::rules::replacement(expected as u64, record.metadata.revision)?;
        let result = self.rows.replace_one(super::write_plan::document_filter(crate::rules::mongo_write::document_cas(&record.metadata.id, &record.metadata.owner_subject, expected)), encode(record)?)
            .await.map_err(|_| DocumentError::Unavailable)?;
        Ok(crate::rules::document_replace(result.matched_count))
    }
    // formal: no decision — Forward the revision and record to the ordinary store when using the default port.
    async fn compare_exchange_grant(
        &self,
        expected: u64,
        record: &StoredDocument,
        recipient: &str,
    ) -> Result<bool, DocumentError> {
        crate::rules::replacement(expected, record.metadata.revision)?;
        super::grants::exchange(
            self.hooks.as_ref(),
            &self.rows,
            expected,
            record,
            encode(record)?,
            recipient,
        )
        .await
    }
    // formal: blocked — MongoDB Collection::replace_one and the source_commit::publish transaction implement the two effects. uses_source_transaction routes the observed flag and the admitted source fence.
    async fn compare_exchange_source(
        &self,
        expected: u64,
        record: &StoredDocument,
        source: &DocumentSourceWrite,
        receipt_key: &str,
    ) -> Result<bool, DocumentError> {
        if !crate::rules::uses_source_transaction(self.source_commits, source) {
            return self.compare_exchange(expected, record).await;
        }
        super::source_commit::publish(self, record, source, Some((expected, receipt_key))).await
    }
    // formal: blocked — MongoDB Collection::find executes the BSON owner and recipient selectors, strict cursor and literal substring search. indexed_listing, listing_search and indexed_listing_identity bind the decoded query and returned index fields.
    async fn list(
        &self,
        subject: &str,
        query: &DocumentQuery,
    ) -> Result<Vec<DocumentListing>, DocumentError> {
        query.validate()?;
        use crate::rules::IndexedListing;
        let plan = crate::rules::indexed_listing_query(subject, query);
        let subject = plan.subject;
        let mut filter = match plan.scope {
            IndexedListing::Owned => doc! {"owner_subject": subject},
            IndexedListing::SharedExcludingOwner => {
                doc! {"recipient_subjects": subject, "owner_subject": {"$ne": subject}}
            }
            IndexedListing::OwnedOrShared => {
                doc! {"$or": [{"owner_subject": subject}, {"recipient_subjects": subject}]}
            }
        };
        if let Some(cursor) = plan.strictly_after {
            filter.insert("_id", doc! {"$gt": cursor});
        }
        if let Some(search) = plan.search {
            // Literal substring only; user input never becomes a regular expression.
            filter.insert(
                "$expr",
                doc! {"$gte": [{"$indexOfCP": ["$title_search", search.to_lowercase()]}, 0]},
            );
        }
        let values: Vec<Document> = self.rows.find(filter).projection(doc! {"record.metadata": 1, "record.shares": 1, "document_schema_version": 1, "owner_subject": 1, "revision": 1}).sort(doc! {"_id": 1})
            .limit(plan.fetch).max_time(std::time::Duration::from_secs(3))
            .await.map_err(|_| DocumentError::Unavailable)?.try_collect().await.map_err(|_| DocumentError::Unavailable)?;
        values
            .iter()
            .map(|value| {
                let record = value
                    .get_document("record")
                    .map_err(|_| DocumentError::Corrupt)?;
                let listing: DocumentListing =
                    mongodb::bson::deserialize_from_document(record.clone())
                        .map_err(|_| DocumentError::Corrupt)?;
                crate::rules::indexed_listing_identity(
                    value.get_i64("document_schema_version").ok(),
                    value.get_str("_id").ok(),
                    value.get_str("owner_subject").ok(),
                    value.get_i64("revision").ok(),
                    &listing.metadata,
                )?;
                Ok(listing)
            })
            .collect()
    }
}
// formal: blocked — mongodb::bson::serialize_to_bson serializes the validated aggregate. recipient_index preserves grant order and bson_revision checks the stored revision width.
pub(super) fn encode(record: &StoredDocument) -> Result<Document, DocumentError> {
    record.validate()?;
    let data = mongodb::bson::serialize_to_bson(record).map_err(|_| DocumentError::Corrupt)?;
    Ok(
        doc! {"_id": &record.metadata.id, "document_schema_version": 1_i64,
        "owner_subject": &record.metadata.owner_subject, "revision": crate::rules::mongo_records::bson_revision(record.metadata.revision)?,
        "title_search": &record.title_search, "recipient_subjects": crate::rules::mongo_records::recipient_index(&record.shares),
        "record": data},
    )
}
// formal: blocked — The BSON codec supplies the indexed scalars to document_envelope_values. The driver compares the recipient array and embedded record as BSON values. | mongo_store::mongo::tests::metadata_roundtrip_rejects_owner_and_index_corruption
pub fn decode(value: &Document) -> Result<StoredDocument, DocumentError> {
    let data = value.get("record").ok_or(DocumentError::Corrupt)?.clone();
    let record: StoredDocument =
        mongodb::bson::deserialize_from_bson(data).map_err(|_| DocumentError::Corrupt)?;
    let expected = encode(&record)?;
    let stored_scalars = envelope_scalars(value);
    let expected_scalars = envelope_scalars(&expected);
    let recipients = expected
        .get("recipient_subjects")
        .is_some_and(|field| value.get("recipient_subjects") == Some(field));
    let embedded = expected
        .get("record")
        .is_some_and(|field| value.get("record") == Some(field));
    document_envelope_values(stored_scalars, expected_scalars, recipients, embedded)?;
    Ok(record)
}

// formal: no decision — Project the five typed scalar observations supplied by BSON.
fn envelope_scalars(row: &Document) -> DocumentEnvelopeScalars<'_> {
    DocumentEnvelopeScalars {
        id: row.get_str("_id").ok(),
        version: row.get_i64("document_schema_version").ok(),
        owner: row.get_str("owner_subject").ok(),
        revision: row.get_i64("revision").ok(),
        title: row.get_str("title_search").ok(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::Bson;

    #[tokio::test]
    async fn document_v1_pins_json_bson_and_source_name() {
        use cma_types::{Authorization, Caller, Capability, SubjectId};
        use std::sync::Arc;

        let rows = Arc::new(memory::MemoryDocuments::default());
        let service = DocumentService::new(
            rows.clone(),
            Arc::new(memory::MemoryDocumentBlobs::default()),
        );
        let caller = Caller::new(
            SubjectId::new("owner"),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let document = service
            .create(
                &caller,
                "create",
                CreateDocument {
                    title: "Title".into(),
                    markdown: "# Source".into(),
                    origin_agent_id: None,
                },
            )
            .await
            .unwrap();
        let mut record = rows.get(&document.id).await.unwrap().unwrap();
        let timestamp = "2026-01-01T00:00:00Z";
        record.metadata.created_at = timestamp.into();
        record.metadata.updated_at = timestamp.into();
        record.revisions[0].metadata.created_at = timestamp.into();
        let expected = concat!(
            r#"{"runtime_author_agent_id":null,"metadata":{"id":"doc_d58fa0b383155a89ae933a66b75f2397","owner_subject":"owner","title":"Title","revision":1,"source_revision":1,"sha256":"4f66d7c1b5c2392663b75c1f11fa296bc50065aa4615feb6e4633adaa991ddae","size_bytes":8,"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z","origin_agent_id":null,"access":"owner"},"title_search":"title","#,
            r#""revisions":[{"metadata":{"revision":1,"title":"Title","sha256":"4f66d7c1b5c2392663b75c1f11fa296bc50065aa4615feb6e4633adaa991ddae","size_bytes":8,"created_at":"2026-01-01T00:00:00Z","author_subject":"owner"},"object_key":"documents/4c1029697ee358715d3a14a2add817c4b01651440de808371f78165ac90dc581/doc_d58fa0b383155a89ae933a66b75f2397/4f66d7c1b5c2392663b75c1f11fa296bc50065aa4615feb6e4633adaa991ddae.md"}],"shares":[],"links":[],"comments":[],"receipts":{},"creation_fingerprint":"9bd54029ed071db7c10d17d2a96cef41667514a5e2497107f5f9d8d003e48933"}"#
        );
        assert_eq!(serde_json::to_string(&record).unwrap(), expected);
        let expected_row = doc! {
            "_id": "doc_d58fa0b383155a89ae933a66b75f2397",
            "document_schema_version": 1_i64,
            "owner_subject": "owner",
            "revision": 1_i64,
            "title_search": "title",
            "recipient_subjects": [],
            "record": {
                "runtime_author_agent_id": null,
                "metadata": {
                    "id": "doc_d58fa0b383155a89ae933a66b75f2397",
                    "owner_subject": "owner",
                    "title": "Title",
                    "revision": 1_i64,
                    "source_revision": 1_i64,
                    "sha256": "4f66d7c1b5c2392663b75c1f11fa296bc50065aa4615feb6e4633adaa991ddae",
                    "size_bytes": 8_i64,
                    "created_at": timestamp,
                    "updated_at": timestamp,
                    "origin_agent_id": null,
                    "access": "owner",
                },
                "title_search": "title",
                "revisions": [{
                    "metadata": {
                        "revision": 1_i64,
                        "title": "Title",
                        "sha256": "4f66d7c1b5c2392663b75c1f11fa296bc50065aa4615feb6e4633adaa991ddae",
                        "size_bytes": 8_i64,
                        "created_at": timestamp,
                        "author_subject": "owner",
                    },
                    "object_key": "documents/4c1029697ee358715d3a14a2add817c4b01651440de808371f78165ac90dc581/doc_d58fa0b383155a89ae933a66b75f2397/4f66d7c1b5c2392663b75c1f11fa296bc50065aa4615feb6e4633adaa991ddae.md",
                }],
                "shares": [],
                "links": [],
                "comments": [],
                "receipts": {},
                "creation_fingerprint": "9bd54029ed071db7c10d17d2a96cef41667514a5e2497107f5f9d8d003e48933",
            },
        };
        let encoded = encode(&record).unwrap();
        assert_eq!(encoded.to_vec().unwrap(), expected_row.to_vec().unwrap());
        assert_eq!(
            serde_json::to_string(&decode(&expected_row).unwrap()).unwrap(),
            expected
        );
    }

    #[tokio::test]
    async fn metadata_roundtrip_rejects_owner_and_index_corruption() {
        use cma_types::{Authorization, Caller, Capability, SubjectId};
        use std::sync::Arc;
        let rows = Arc::new(memory::MemoryDocuments::default());
        let service = DocumentService::new(
            rows.clone(),
            Arc::new(memory::MemoryDocumentBlobs::default()),
        );
        let caller = Caller::new(
            SubjectId::new("owner"),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let document = service
            .create(
                &caller,
                "create",
                CreateDocument {
                    title: "Title".into(),
                    markdown: "# Source".into(),
                    origin_agent_id: None,
                },
            )
            .await
            .unwrap();
        let record = rows.get(&document.id).await.unwrap().unwrap();
        let mut encoded = encode(&record).unwrap();
        assert_eq!(decode(&encoded).unwrap().metadata, document);
        encoded.insert("extra", "ignored");
        assert_eq!(decode(&encoded).unwrap().metadata, document);
        for (field, malformed) in [
            ("owner_subject", Bson::String("another-owner".into())),
            ("document_schema_version", Bson::Int32(1)),
            ("revision", Bson::Int32(1)),
            ("title_search", Bson::String("TITLE".into())),
            ("recipient_subjects", Bson::Null),
        ] {
            let mut wrong = encoded.clone();
            wrong.insert(field, malformed);
            assert!(matches!(decode(&wrong), Err(DocumentError::Corrupt)), "{field}");
        }
        encoded.remove("_id");
        assert!(matches!(decode(&encoded), Err(DocumentError::Corrupt)));
    }
}
