#![cfg(feature = "test-support")]

use cma_documents::document_artifacts::*;
use cma_types::{AgentId, Authorization, Caller, Capability, SubjectId};
use std::sync::{Arc, Mutex};

fn caller(subject: &str) -> Caller {
    Caller::new(
        SubjectId::new(subject),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

fn create() -> CreateDocument {
    CreateDocument {
        title: "Title".into(),
        markdown: "# Source".into(),
        origin_agent_id: None,
    }
}

fn service() -> (Arc<DocumentService>, Arc<memory::MemoryDocuments>) {
    let store = Arc::new(memory::MemoryDocuments::default());
    let service = DocumentService::new(
        store.clone(),
        Arc::new(memory::MemoryDocumentBlobs::default()),
    )
    .with_directory(memory::recipient_directory(&["reader", "owner"]));
    (service, store)
}

#[tokio::test]
async fn source_names_and_revision_bytes_survive_metadata_only_edits() {
    let (service, store) = service();
    let owner = caller("owner");
    let document = service.create(&owner, "create", create()).await.unwrap();
    assert_eq!(document.id, "doc_d58fa0b383155a89ae933a66b75f2397");
    let record = store.get(&document.id).await.unwrap().unwrap();
    assert_eq!(
        record.creation_fingerprint,
        "9bd54029ed071db7c10d17d2a96cef41667514a5e2497107f5f9d8d003e48933"
    );
    assert_eq!(record.revisions[0].object_key, "documents/4c1029697ee358715d3a14a2add817c4b01651440de808371f78165ac90dc581/doc_d58fa0b383155a89ae933a66b75f2397/4f66d7c1b5c2392663b75c1f11fa296bc50065aa4615feb6e4633adaa991ddae.md");
    assert_eq!(
        serde_json::to_string(&record.metadata.access).unwrap(),
        r#""owner""#
    );
    let edit = service
        .update(
            &owner,
            &document.id,
            "rename",
            UpdateDocument {
                expected_revision: 1,
                title: Some("Renamed".into()),
                markdown: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        (edit.revision, edit.source_revision, edit.size_bytes),
        (2, 2, 8)
    );
    let updated = store.get(&document.id).await.unwrap().unwrap();
    assert_eq!(updated.revisions[0].metadata.title, "Title");
    assert_eq!(updated.revisions[1].metadata.title, "Renamed");
    assert_eq!(updated.title_search, "renamed");
    assert_eq!(updated.receipts.len(), 1);
    let receipt = updated.receipts.values().next().unwrap();
    assert_eq!(receipt.outcome.document.title, "Renamed");
    assert_eq!(receipt.outcome.document.revision, 2);
    let replay = service
        .update(
            &owner,
            &document.id,
            "rename",
            UpdateDocument {
                expected_revision: 1,
                title: Some("Renamed".into()),
                markdown: None,
            },
        )
        .await
        .unwrap();
    assert_eq!((replay.title.as_str(), replay.revision), ("Renamed", 2));
    assert_eq!(
        updated.revisions[0].object_key,
        updated.revisions[1].object_key
    );
    assert_eq!(
        service
            .source(&owner, &document.id, None, Some(1))
            .await
            .unwrap()
            .markdown,
        "# Source"
    );
    let mut old = serde_json::to_value(record).unwrap();
    old.as_object_mut()
        .unwrap()
        .remove("runtime_author_agent_id");
    let decoded: StoredDocument = serde_json::from_value(old).unwrap();
    assert_eq!(decoded.runtime_author_agent_id, None);
    decoded.validate().unwrap();
}

#[tokio::test]
async fn sharing_and_comments_use_the_current_grant_and_source_revision() {
    let (service, _) = service();
    let owner = caller("owner");
    let reader = caller("reader");
    let id = service.create(&owner, "create", create()).await.unwrap().id;
    let grant = GrantDocument {
        expected_revision: 1,
        permission: DocumentPermission::Read,
    };
    assert_eq!(
        service
            .grant(&owner, &id, "self", "owner", grant.clone())
            .await,
        Err(DocumentError::InvalidShareRecipient)
    );
    let shared = service
        .grant(&owner, &id, "grant", "reader", grant)
        .await
        .unwrap();
    assert_eq!((shared.revision, shared.source_revision), (2, 1));
    let comment = CreateDocumentComment {
        body: "Note".into(),
        document_revision: None,
    };
    assert_eq!(
        service
            .comment(&reader, &id, None, "note", comment.clone())
            .await
            .unwrap_err(),
        DocumentError::NotFound
    );
    let token = "ab".repeat(32);
    let link = service
        .create_link(
            &owner,
            &id,
            "link",
            CreateDocumentLink {
                expected_revision: 2,
                permission: DocumentPermission::Comment,
                token: token.clone(),
            },
        )
        .await
        .unwrap()
        .link
        .unwrap();
    assert_eq!(
        service
            .read(&reader, &id, Some(&token))
            .await
            .unwrap()
            .access,
        DocumentAccess::Comment
    );
    let result = service
        .comment(&reader, &id, Some(&token), "note", comment.clone())
        .await
        .unwrap();
    assert_eq!(result.comment.unwrap().document_revision, 1);
    assert_eq!(
        (result.document.revision, result.document.source_revision),
        (4, 1)
    );
    service
        .revoke_link(&owner, &id, "revoke", &link.id, 4)
        .await
        .unwrap();
    assert_eq!(
        service
            .read(&reader, &id, Some(&token))
            .await
            .unwrap()
            .access,
        DocumentAccess::Read
    );
    assert_eq!(
        service
            .comment(&reader, &id, Some(&token), "note", comment)
            .await
            .unwrap_err(),
        DocumentError::NotFound
    );
}

#[tokio::test]
async fn revision_and_comment_pages_resume_strictly_after_the_returned_cursor() {
    let (service, _) = service();
    let owner = caller("owner");
    let id = service.create(&owner, "create", create()).await.unwrap().id;
    for (expected_revision, title) in [(1, "Second"), (2, "Third")] {
        service
            .update(
                &owner,
                &id,
                title,
                UpdateDocument {
                    expected_revision,
                    title: Some(title.into()),
                    markdown: None,
                },
            )
            .await
            .unwrap();
    }
    let first = service.revisions(&owner, &id, None, 1, 1).await.unwrap();
    assert_eq!(first.items.len(), 1);
    assert_eq!(
        (first.items[0].revision, first.items[0].title.as_str()),
        (2, "Second")
    );
    assert_eq!(first.next.as_deref(), Some("2"));
    let next = service.revisions(&owner, &id, None, 2, 1).await.unwrap();
    assert_eq!(next.items.len(), 1);
    assert_eq!(
        (next.items[0].revision, next.items[0].title.as_str()),
        (3, "Third")
    );
    assert_eq!(next.next, None);

    for key in ["comment-a", "comment-b", "comment-c"] {
        service
            .comment(
                &owner,
                &id,
                None,
                key,
                CreateDocumentComment {
                    body: key.into(),
                    document_revision: None,
                },
            )
            .await
            .unwrap();
    }
    let first = service.comments(&owner, &id, None, None, 1).await.unwrap();
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.items[0].id, "dcm_1d95e1e61fda567b8bc989804b63b348");
    assert_eq!(first.items[0].body, "comment-b");
    assert_eq!(
        first.next.as_deref(),
        Some("dcm_1d95e1e61fda567b8bc989804b63b348")
    );
    let page = service
        .comments(&owner, &id, None, first.next.as_deref(), 2)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].id, "dcm_a134cb1ae1265b6a88413db55d141c5f");
    assert_eq!(page.items[1].id, "dcm_b79e76e27dd552ffb2007c641a7ba52c");
    assert_eq!(page.next, None);
}

#[tokio::test]
async fn stored_document_requires_owner_access_and_the_exact_normalized_title() {
    let (service, store) = service();
    let owner = caller("owner");
    let mut body = create();
    body.title = "Ärende".into();
    let document = service.create(&owner, "create", body).await.unwrap();
    let mut stored = store.get(&document.id).await.unwrap().unwrap();
    assert_eq!(stored.title_search, "ärende");
    assert_eq!(stored.validate(), Ok(()));

    stored.title_search = "Ärende".into();
    assert_eq!(stored.validate(), Err(DocumentError::Corrupt));

    stored.title_search = "ärende".into();
    stored.metadata.access = DocumentAccess::Read;
    assert_eq!(stored.validate(), Err(DocumentError::Corrupt));
}

#[tokio::test]
async fn byte_limits_and_invalid_inputs_precede_publication() {
    let (service, _) = service();
    let owner = caller("owner");
    let mut body = create();
    body.title = "é".repeat(120);
    body.markdown = "x".repeat(1_048_576);
    let doc = service.create(&owner, "last", body.clone()).await.unwrap();
    assert_eq!(doc.size_bytes, 1_048_576);
    body.title.push('x');
    assert_eq!(
        service.create(&owner, "long-title", body.clone()).await,
        Err(DocumentError::Invalid)
    );
    body.markdown.push('x');
    assert_eq!(
        service.create(&owner, "too-big", body).await,
        Err(DocumentError::SourceTooLarge)
    );
    assert_eq!(
        service.create(&owner, " spaced", create()).await,
        Err(DocumentError::Invalid)
    );
    assert_eq!(
        service
            .update(
                &owner,
                &doc.id,
                "stale",
                UpdateDocument {
                    expected_revision: 0,
                    title: Some("New".into()),
                    markdown: None,
                }
            )
            .await,
        Err(DocumentError::Conflict)
    );
}

struct ErasingOwner(SubjectId);

#[async_trait::async_trait]
impl DocumentAccountStanding for ErasingOwner {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, DocumentError> {
        Ok(subject == &self.0)
    }

    async fn authoritative(&self, subject: &SubjectId) -> Result<bool, DocumentError> {
        self.erasing(subject).await
    }
}

#[derive(Debug, PartialEq, Eq)]
enum SourceCall {
    CallerStanding,
    OwnerStanding,
    ReadBlob,
}

struct SourcePorts {
    blobs: memory::MemoryDocumentBlobs,
    calls: Mutex<Vec<SourceCall>>,
    erase_before_read: bool,
}

#[async_trait::async_trait]
impl DocumentBlobStore for SourcePorts {
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), DocumentError> {
        self.blobs.put(key, bytes).await
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>, DocumentError> {
        self.calls.lock().unwrap().push(SourceCall::ReadBlob);
        self.blobs.get(key).await
    }
}

#[async_trait::async_trait]
impl DocumentAccountStanding for SourcePorts {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, DocumentError> {
        let mut calls = self.calls.lock().unwrap();
        match subject.as_str() {
            "reader" => {
                calls.push(SourceCall::CallerStanding);
                Ok(false)
            }
            "owner" => {
                let read_blob = calls.contains(&SourceCall::ReadBlob);
                calls.push(SourceCall::OwnerStanding);
                Ok(self.erase_before_read || read_blob)
            }
            _ => panic!("unexpected standing subject"),
        }
    }

    async fn authoritative(&self, _: &SubjectId) -> Result<bool, DocumentError> {
        panic!("unexpected standing port")
    }
}

#[tokio::test]
async fn source_requires_owner_standing_before_and_after_reading_the_blob() {
    use SourceCall::{CallerStanding, OwnerStanding, ReadBlob};

    for (erase_before_read, expected_calls) in [
        (true, &[CallerStanding, OwnerStanding][..]),
        (
            false,
            &[
                CallerStanding,
                OwnerStanding,
                ReadBlob,
                CallerStanding,
                OwnerStanding,
            ][..],
        ),
    ] {
        let ports = Arc::new(SourcePorts {
            blobs: memory::MemoryDocumentBlobs::default(),
            calls: Mutex::new(Vec::new()),
            erase_before_read,
        });
        let store = Arc::new(memory::MemoryDocuments::default());
        let service = DocumentService::new(store, ports.clone())
            .with_directory(memory::recipient_directory(&["reader", "owner"]));
        let owner = caller("owner");
        let doc = service.create(&owner, "create", create()).await.unwrap();
        service
            .grant(
                &owner,
                &doc.id,
                "grant-reader",
                "reader",
                GrantDocument {
                    expected_revision: 1,
                    permission: DocumentPermission::Read,
                },
            )
            .await
            .unwrap();
        let service = service.with_account_standing(ports.clone());

        let result = service.source(&caller("reader"), &doc.id, None, None).await;

        assert!(matches!(
            result,
            Err(DocumentError::AccountDeletionInProgress)
        ));
        assert_eq!(ports.calls.lock().unwrap().as_slice(), expected_calls);
    }
}

#[tokio::test]
async fn list_cursor_advances_past_an_erasing_owner() {
    let (service, _) = service();
    for subject in ["beta", "alpha"] {
        let owner = caller(subject);
        let document = service.create(&owner, "create", create()).await.unwrap();
        service
            .grant(
                &owner,
                &document.id,
                "share",
                "reader",
                GrantDocument {
                    expected_revision: 1,
                    permission: DocumentPermission::Read,
                },
            )
            .await
            .unwrap();
    }
    let service = service.with_account_standing(Arc::new(ErasingOwner(SubjectId::new("beta"))));
    let reader = caller("reader");
    let mut query = DocumentQuery {
        limit: Some(1),
        scope: Some("shared".into()),
        ..Default::default()
    };

    let first = service.list(&reader, &query).await.unwrap();
    assert!(first.items.is_empty());
    assert_eq!(
        first.next.as_deref(),
        Some("doc_1dd0185a67825db9bc3fbe459d4fdc93")
    );

    query.cursor = first.next;
    let second = service.list(&reader, &query).await.unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].id, "doc_c69d20c47d755280aa39f33f1623972b");
    assert_eq!(second.items[0].access, DocumentAccess::Read);
    assert_eq!(second.next, None);
}

#[derive(Clone, Eq, PartialEq)]
struct Requester {
    owner: SubjectId,
    agent: AgentId,
    conversation: String,
}

impl DocumentRuntimeIdentity for Requester {
    fn owner(&self) -> &SubjectId {
        &self.owner
    }
    fn agent(&self) -> &AgentId {
        &self.agent
    }
}

struct Runtime(Mutex<Requester>);

#[async_trait::async_trait]
impl DocumentRuntimeAuthentication for Runtime {
    type Identity = Requester;

    async fn authenticate(&self, _: &str) -> Result<Requester, DocumentError> {
        Ok(self.0.lock().unwrap().clone())
    }
}

#[tokio::test]
async fn runtime_rechecks_the_full_identity_before_delivering_a_revision() {
    let (service, store) = service();
    let auth = Runtime(Mutex::new(Requester {
        owner: SubjectId::new("owner"),
        agent: AgentId("agt_00000000000000000000000000000001".into()),
        conversation: "first".into(),
    }));
    let mut body = create();
    body.origin_agent_id = Some("agt_00000000000000000000000000000002".into());
    let doc = service
        .create_for_agent(&auth, "fixture", "publish", body)
        .await
        .unwrap();
    assert_eq!(
        doc.origin_agent_id.as_deref(),
        Some("agt_00000000000000000000000000000001")
    );
    let saved = store.get(&doc.id).await.unwrap().unwrap();
    assert_eq!(saved.runtime_author_agent_id, doc.origin_agent_id);
    let view = service
        .deliverable_for_agent(&auth, "fixture", &doc.id, 1, |agent, revision| {
            assert_eq!(agent.as_str(), "agt_00000000000000000000000000000001");
            assert_eq!(revision.title, "Title");
            auth.0.lock().unwrap().conversation = "second".into();
            Ok(revision.revision)
        })
        .await;
    assert_eq!(view, Err(DocumentError::NotFound));
    auth.0.lock().unwrap().agent = AgentId("agt_00000000000000000000000000000002".into());
    assert_eq!(
        service
            .update_for_agent(
                &auth,
                "fixture",
                &doc.id,
                "update",
                UpdateDocument {
                    expected_revision: 1,
                    title: Some("New".into()),
                    markdown: None,
                }
            )
            .await,
        Err(DocumentError::NotFound)
    );
}

#[derive(Debug, PartialEq, Eq)]
enum CreationCall {
    Tombstone,
    Get,
    Upload,
    InsertSource,
}

enum CreationOutcome {
    Deleted,
    Existing,
    LostWithoutRecord,
    LostToMatchingRecord,
    LostToDifferentRecord,
}

struct CreationPorts {
    outcome: CreationOutcome,
    calls: Mutex<Vec<CreationCall>>,
    winner: Mutex<Option<StoredDocument>>,
}

#[async_trait::async_trait]
impl DocumentStore for CreationPorts {
    async fn get(&self, _: &str) -> Result<Option<StoredDocument>, DocumentError> {
        self.calls.lock().unwrap().push(CreationCall::Get);
        Ok(self.winner.lock().unwrap().clone())
    }

    async fn tombstone(&self, id: &str) -> Result<Option<DocumentTombstone>, DocumentError> {
        self.calls.lock().unwrap().push(CreationCall::Tombstone);
        Ok(
            matches!(self.outcome, CreationOutcome::Deleted).then(|| DocumentTombstone {
                owner_hash: "a".repeat(64),
                request_hash: "b".repeat(64),
                expected_revision: 1,
                receipt: DocumentDeletionReceipt {
                    id: id.to_owned(),
                    revision: 2,
                    deleted_at: "2025-01-01T00:00:00Z".into(),
                },
            }),
        )
    }

    async fn insert(&self, record: &StoredDocument) -> Result<bool, DocumentError> {
        self.calls.lock().unwrap().push(CreationCall::InsertSource);
        match self.outcome {
            CreationOutcome::LostToMatchingRecord => {
                let mut winner = record.clone();
                winner.metadata.title = "Stored winner".into();
                *self.winner.lock().unwrap() = Some(winner);
            }
            CreationOutcome::LostToDifferentRecord => {
                let mut winner = record.clone();
                winner.creation_fingerprint = "b".repeat(64);
                *self.winner.lock().unwrap() = Some(winner);
            }
            _ => {}
        }
        Ok(false)
    }

    async fn compare_exchange(&self, _: u64, _: &StoredDocument) -> Result<bool, DocumentError> {
        panic!("creation must not replace a stored document");
    }

    async fn list(
        &self,
        _: &str,
        _: &DocumentQuery,
    ) -> Result<Vec<DocumentListing>, DocumentError> {
        panic!("creation must not list stored documents");
    }
}

#[async_trait::async_trait]
impl DocumentBlobStore for CreationPorts {
    async fn put(&self, _: &str, _: Vec<u8>) -> Result<(), DocumentError> {
        self.calls.lock().unwrap().push(CreationCall::Upload);
        Ok(())
    }

    async fn get(&self, _: &str) -> Result<Vec<u8>, DocumentError> {
        panic!("creation must not read a source blob");
    }
}

#[tokio::test]
async fn creation_checks_tombstones_first_and_resolves_a_lost_insert_from_storage() {
    use CreationCall::{Get, InsertSource, Tombstone, Upload};

    for (outcome, expected) in [
        (CreationOutcome::Deleted, Err(DocumentError::NotFound)),
        (CreationOutcome::Existing, Ok("Original record")),
        (
            CreationOutcome::LostWithoutRecord,
            Err(DocumentError::Unavailable),
        ),
        (CreationOutcome::LostToMatchingRecord, Ok("Stored winner")),
        (
            CreationOutcome::LostToDifferentRecord,
            Err(DocumentError::IdempotencyConflict),
        ),
    ] {
        let existing = matches!(outcome, CreationOutcome::Existing);
        let deleted = matches!(outcome, CreationOutcome::Deleted);
        let seed = if existing {
            let (fixture, store) = service();
            let created = fixture
                .create(&caller("owner"), "create", create())
                .await
                .unwrap();
            let mut record = store.get(&created.id).await.unwrap().unwrap();
            record.metadata.title = "Original record".into();
            Some(record)
        } else {
            None
        };
        let ports = Arc::new(CreationPorts {
            outcome,
            calls: Mutex::new(Vec::new()),
            winner: Mutex::new(seed),
        });
        let service = DocumentService::new(ports.clone(), ports.clone());
        let result = service.create(&caller("owner"), "create", create()).await;

        assert_eq!(
            result
                .as_ref()
                .map(|view| view.title.as_str())
                .map_err(|error| *error),
            expected
        );
        let calls = ports.calls.lock().unwrap();
        if deleted {
            assert_eq!(calls.as_slice(), &[Tombstone]);
        } else if existing {
            assert_eq!(calls.as_slice(), &[Tombstone, Get]);
        } else {
            assert_eq!(
                calls.as_slice(),
                &[Tombstone, Get, Upload, InsertSource, Get]
            );
        }
    }
}

#[tokio::test]
async fn quota_reclaim_receipts_are_visible_only_to_the_original_owner() {
    let (service, _) = service();
    let service = service.with_deletion_enabled(true);
    let owner = caller("owner");
    let doc = service.create(&owner, "create", create()).await.unwrap();

    assert_eq!(
        service.quota(&owner, Some(&doc.id)).await,
        Err(DocumentError::NotFound)
    );
    service.delete(&owner, &doc.id, "delete", 1).await.unwrap();

    assert_eq!(
        service.quota(&caller("reader"), Some(&doc.id)).await,
        Err(DocumentError::NotFound)
    );
    assert_eq!(
        service.quota(&owner, Some(&doc.id)).await,
        Ok((DocumentQuotaSnapshot::Disabled, false))
    );
}
