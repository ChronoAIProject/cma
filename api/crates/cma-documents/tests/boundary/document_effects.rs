use cma_documents::document_artifacts::DocumentQuotaSnapshot;
use cma_documents::rules::*;
use DocumentError::*;

#[test]
fn deletion_and_quota_dispatch() {
    let id = "doc_00000000000000000000000000000001";
    assert_eq!(deletion_id(id.as_bytes()), Ok(()));
    assert_eq!(deletion_id(b"missing"), Err(NotFound));
    assert_eq!(deletion_owner_read(Ok(7)), Ok(Some(7)));
    assert_eq!(deletion_owner_read::<u64>(Err(NotFound)), Ok(None));
    assert_eq!(
        deletion_owner_read::<u64>(Err(Unavailable)),
        Err(Unavailable)
    );
    assert_eq!(deletion_owner_read::<u64>(Err(Corrupt)), Err(Corrupt));
    assert_eq!(quota_receipt_request(None), Ok(None));
    assert_eq!(quota_receipt_request(Some(id)), Ok(Some(id)));
    assert_eq!(quota_receipt_request(Some("wrong")), Err(Invalid));
    assert_eq!(required_tombstone(Some(7)), Ok(7));
    assert_eq!(required_tombstone::<u64>(None), Err(NotFound));
    assert_eq!(quota_port(Some(7)), Ok(7));
    assert_eq!(
        quota_port::<u64>(None),
        Err(DocumentQuotaSnapshot::Disabled)
    );
}

#[test]
fn recipient_directory_dispatch() {
    assert_eq!(share_display::<u64, u64>(Some(Ok(7))), (Some(7), false));
    assert_eq!(share_display::<u64, u64>(Some(Err(5))), (None, true));
    assert_eq!(share_display::<u64, u64>(None), (None, false));
    assert_eq!(exact_recipient_query("alice", "alice"), None);
    assert_eq!(exact_recipient_query("alice", "bob"), Some("bob"));
    assert_eq!(exact_recipient_query("alice", " bob"), None);
    assert_eq!(
        exact_recipient_standing(&Some(7), "bob"),
        Some(("bob", true))
    );
    assert_eq!(exact_recipient_standing::<u64>(&None, "bob"), None);
    assert_eq!(
        fuzzy_recipient_standing("alice", "bob"),
        Some(("bob", false))
    );
    assert_eq!(fuzzy_recipient_standing("alice", "alice"), None);
    assert_eq!(fuzzy_recipient_standing("alice", "bob\n"), None);
    assert_eq!(recipient_lookup(false, Some(7)), Ok(7));
    assert_eq!(
        recipient_lookup(true, Some(7)),
        Err(ShareRecipientUnavailable)
    );
    assert_eq!(
        recipient_lookup::<u64>(true, None),
        Err(ShareRecipientUnavailable)
    );
    assert_eq!(
        recipient_lookup::<u64>(false, None),
        Err(RecipientDirectoryUnavailable)
    );
}

fn initial(guarded: bool) -> (DocumentView, StoredRevision, Option<String>) {
    let mut initial = initial_document(
        "doc_00000000000000000000000000000001".into(),
        "alice".into(),
        "Title".into(),
        Some("agt_00000000000000000000000000000001".into()),
        ("a".repeat(64), 4, "object".into()),
        "time".into(),
        guarded,
    );
    assert!(initial.shares.is_empty() && initial.links.is_empty() && initial.comments.is_empty());
    (
        initial.metadata,
        initial.revisions.pop().unwrap(),
        initial.runtime_author,
    )
}

#[test]
fn document_creation_and_source_fields() {
    assert_eq!(document_creation_input("Title", b"source", None), Ok(()));
    assert_eq!(document_creation_input("Title", b"", None), Err(Invalid));
    assert_eq!(document_creation_input(" ", b"source", None), Err(Invalid));
    assert_eq!(
        document_creation_input("Title", b"source", Some("doc_wrong")),
        Err(Invalid)
    );
    assert_eq!(
        document_creation_input("", &[0; 1_048_577], None),
        Err(SourceTooLarge)
    );
    assert_eq!(document_source_digest(4, 4, "digest", "digest"), Ok(()));
    assert_eq!(
        document_source_digest(4, 4, "other", "digest"),
        Err(Corrupt)
    );
    assert_eq!(
        document_source_digest(3, 4, "digest", "digest"),
        Err(Corrupt)
    );
    assert_eq!(comment_cursor(None), Ok(()));
    assert_eq!(
        comment_cursor(Some("dcm_00000000000000000000000000000001")),
        Ok(())
    );
    assert_eq!(
        comment_cursor(Some("doc_00000000000000000000000000000001")),
        Err(Invalid)
    );
    use std::cmp::Ordering;
    assert_eq!(document_key_order(b"dcm_a", b"dcm_aa"), Ordering::Less);
    assert_eq!(document_key_order(b"dcm_b", b"dcm_a"), Ordering::Greater);
    assert_eq!(document_key_order(b"dcm_a", b"dcm_a"), Ordering::Equal);
    let (view, row, author) = initial(false);
    assert_eq!(author, None);
    assert_eq!(view.revision, 1);
    assert_eq!(view.source_revision, 1);
    assert_eq!(view.owner_subject, "alice");
    assert_eq!(view.title, "Title");
    assert_eq!(view.access, DocumentAccess::Owner);
    assert_eq!(view.created_at, "time");
    assert_eq!(view.updated_at, "time");
    assert_eq!(row.metadata.revision, 1);
    assert_eq!(row.metadata.author_subject, "alice");
    assert_eq!(row.metadata.title, "Title");
    assert_eq!(row.metadata.created_at, "time");
    assert_eq!(row.metadata.size_bytes, 4);
    assert_eq!(row.metadata.sha256, "a".repeat(64));
    assert_eq!(row.object_key, "object");
    assert_eq!(
        initial(true).2.as_deref(),
        Some("agt_00000000000000000000000000000001")
    );
}

#[test]
fn stored_document_aggregate_boundaries() {
    let (view, row, _) = initial(false);
    let rows = [row];
    let collections = || StoredDocumentCollections {
        history: &rows,
        grants: &[],
        links: &[],
        comments: &[],
        receipts: 0,
    };
    let times = (Some(1), Some(2));
    assert_eq!(
        stored_document_metadata(&view, "title", "title", None, collections(), times),
        Ok(())
    );
    assert_eq!(
        stored_document_metadata(
            &view,
            "title",
            "title",
            None,
            collections(),
            (Some(1), None)
        ),
        Err(Corrupt)
    );
    assert_eq!(
        stored_document_metadata(&view, "Title", "title", None, collections(), times),
        Err(Corrupt)
    );
    assert_eq!(
        stored_document_metadata(&view, "title", "title", Some("other"), collections(), times),
        Err(Corrupt)
    );
    let keys = ["object".to_owned()];
    assert_eq!(
        stored_document_collections(&view, &rows, &keys, &[], &[], &[]),
        Ok(())
    );
    assert_eq!(
        stored_document_collections(&view, &rows, &["wrong".into()], &[], &[], &[]),
        Err(Corrupt)
    );
    let grant = DocumentShare {
        subject: "alice".into(),
        permission: DocumentPermission::Read,
    };
    assert_eq!(
        stored_document_collections(&view, &rows, &keys, &[grant], &[], &[]),
        Err(Corrupt)
    );
    let link = StoredLink {
        metadata: DocumentLink {
            id: "bad".into(),
            permission: DocumentPermission::Read,
            created_at: "time".into(),
        },
        token_sha256: String::new(),
    };
    assert_eq!(
        stored_document_collections(&view, &rows, &keys, &[], &[link], &[]),
        Err(Corrupt)
    );
}

fn evidence(version: &'static str) -> DocumentRequesterEvidence<'static> {
    DocumentRequesterEvidence {
        sandbox: "sandbox",
        conversation: "conversation",
        runtime: ("runtime", version, "time", None, Some(9)),
        creation: vec![7],
    }
}

#[test]
fn mutation_and_runtime_fields() {
    let (mut view, row, _) = initial(false);
    assert_eq!(prior_source_key(&[]), Err(Corrupt));
    assert_eq!(prior_source_key(&[row]), Ok("object"));
    assert_eq!(edit_source(&mut view, "old".into(), None), "old");
    assert_eq!(view.size_bytes, 4);
    assert_eq!(view.sha256, "a".repeat(64));
    assert_eq!(
        edit_source(
            &mut view,
            "old".into(),
            Some(("new".into(), "new-digest".into(), 8))
        ),
        "new"
    );
    assert_eq!(view.size_bytes, 8);
    assert_eq!(view.sha256, "new-digest");
    let comment = DocumentComment {
        id: "comment".into(),
        author_subject: "alice".into(),
        body: "body".into(),
        document_revision: 1,
        created_at: "time".into(),
    };
    let link = DocumentLink {
        id: "link".into(),
        permission: DocumentPermission::Read,
        created_at: "time".into(),
    };
    let links = [
        StoredLink {
            metadata: DocumentLink {
                id: "older".into(),
                ..link.clone()
            },
            token_sha256: "older-token".into(),
        },
        StoredLink {
            metadata: link,
            token_sha256: "new-token".into(),
        },
    ];
    let add = Command::Comment(CreateDocumentComment {
        body: "body".into(),
        document_revision: Some(1),
    });
    let revoke = Command::Revoke("reader".into(), 1);
    let publish = Command::Link(CreateDocumentLink {
        expected_revision: 1,
        permission: DocumentPermission::Read,
        token: "token".into(),
    });
    let added = mutation_payload(&add, view.clone(), std::slice::from_ref(&comment), &links);
    assert_eq!(added.comment, Some(comment.clone()));
    assert_eq!(added.link, None);
    let linked = mutation_payload(&publish, view.clone(), &[], &links);
    assert_eq!(linked.comment, None);
    assert_eq!(
        linked.link,
        Some(DocumentLink {
            id: "link".into(),
            permission: DocumentPermission::Read,
            created_at: "time".into(),
        })
    );
    let removed = mutation_payload(&revoke, view, &[comment], &links);
    assert_eq!((removed.comment, removed.link), (None, None));
    let mut origin = Some("old".into());
    assert_eq!(
        runtime_creation_subject("alice", "agent", &mut origin),
        "alice"
    );
    assert_eq!(origin.as_deref(), Some("agent"));
    assert!(requester_still_current(
        ("owner", "agent", evidence("v1")),
        ("owner", "agent", evidence("v1"))
    ));
    assert!(!requester_still_current(
        ("owner", "agent", evidence("v2")),
        ("owner", "agent", evidence("v1"))
    ));
    assert!(!requester_still_current(
        ("other", "agent", evidence("v1")),
        ("owner", "agent", evidence("v1"))
    ));
    assert_eq!(
        runtime_request_authority(
            ("owner", "agent", evidence("v1")),
            ("owner", "agent", evidence("v1")),
            Some(("owner", Some("other"))),
        ),
        Err(NotFound)
    );
    assert_eq!(
        runtime_request_authority(
            ("owner", "agent", evidence("v1")),
            ("owner", "agent", evidence("v1")),
            Some(("owner", Some("agent"))),
        ),
        Ok(())
    );
    let mut changed = evidence("v1");
    changed.creation = vec![8];
    assert!(!requester_still_current(
        ("owner", "agent", changed),
        ("owner", "agent", evidence("v1"))
    ));
}
