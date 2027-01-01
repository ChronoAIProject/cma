use cma_documents::document_artifacts::*;
use cma_documents::rules::Command;
use serde::{de::DeserializeOwned, Serialize};

fn pin<T: Serialize + DeserializeOwned>(literal: &str) {
    let value: T = serde_json::from_str(literal).unwrap();
    assert_eq!(serde_json::to_string(&value).unwrap(), literal);
}

#[test]
fn document_authority_and_deliverable_fields_keep_the_original_wire_shape() {
    use cma_documents::agent_artifact_requests::AgentArtifactMetadata;
    use cma_documents::agent_artifacts::ArtifactBinding;
    use cma_documents::deliverable_reference::DeliverableReference;
    use cma_types::SubjectId;

    pin::<AgentArtifactMetadata>(
        r#"{"id":"artifact","agent_id":"agent","name":"report","media_type":"text/plain","size_bytes":5,"sha256":"digest","created_at":"time"}"#,
    );
    for kind in ["person", "organization"] {
        let binding = format!(
            r#"{{"sandbox_id":"sandbox","sandbox_created_at":"sandbox-time","workspace_id":"workspace","workspace_created_at":"workspace-time","worktree_id":"worktree","worktree_identity_sha256":"identity","agent_id":"agent","agent_created_at":"agent-time","owner":{{"kind":"{kind}","subject":"subject"}}}}"#,
        );
        pin::<ArtifactBinding>(&binding);
        let extra = binding.replace(r#""subject":"subject""#, r#""subject":"subject","extra":true"#);
        assert!(serde_json::from_str::<ArtifactBinding>(&extra).is_err());
    }
    for resource in [
        r#"{"kind":"agent_artifact","id":"artifact"}"#,
        r#"{"kind":"document","id":"document","revision":7}"#,
        r#"{"kind":"live_file","path":"report.txt"}"#,
    ] {
        let reference = format!(
            r#"{{"agent_id":"agent","resource":{resource},"name":"report","media_type":"text/plain","size_bytes":5,"sha256":"digest"}}"#,
        );
        pin::<DeliverableReference>(&reference);
        let extra = reference.replacen(r#"{"kind":"#, r#"{"extra":true,"kind":"#, 1);
        assert!(serde_json::from_str::<DeliverableReference>(&extra).is_err());
    }
    let recipient = DocumentShareRecipient {
        subject: SubjectId::new("subject"),
        display_name: None,
    };
    assert_eq!(
        serde_json::to_string(&recipient).unwrap(),
        r#"{"subject":"subject","display_name":null}"#,
    );
}

#[test]
fn document_codec_preserves_names_order_and_request_boundaries() {
    pin::<DocumentPermission>(r#""comment""#);
    pin::<DocumentAccess>(r#""owner""#);
    pin::<UpdateDocument>(r#"{"expected_revision":7,"title":null,"markdown":"source"}"#);
    pin::<GrantDocument>(r#"{"expected_revision":8,"permission":"read"}"#);
    pin::<CreateDocumentLink>(r#"{"expected_revision":9,"permission":"comment","token":"token"}"#);
    pin::<CreateDocumentComment>(r#"{"body":"comment","document_revision":2}"#);
    pin::<DocumentShare>(r#"{"subject":"reader","permission":"read"}"#);
    pin::<DocumentComment>(
        r#"{"id":"comment","author_subject":"owner","body":"body","document_revision":7,"created_at":"time"}"#,
    );
    pin::<DocumentMutation>(
        r#"{"document":{"id":"doc","owner_subject":"owner","title":"title","revision":7,"source_revision":5,"sha256":"hash","size_bytes":5,"created_at":"start","updated_at":"end","origin_agent_id":null,"access":"read"}}"#,
    );
    pin::<DocumentMutation>(
        r#"{"document":{"id":"doc","owner_subject":"owner","title":"title","revision":7,"source_revision":5,"sha256":"hash","size_bytes":5,"created_at":"start","updated_at":"end","origin_agent_id":null,"access":"read"},"comment":{"id":"comment","author_subject":"owner","body":"body","document_revision":7,"created_at":"time"},"link":{"id":"link","permission":"comment","created_at":"time"}}"#,
    );
    pin::<StoredLink>(
        r#"{"metadata":{"id":"link","permission":"comment","created_at":"time"},"token_sha256":"digest"}"#,
    );
    pin::<StoredRevision>(
        r#"{"metadata":{"revision":7,"title":"title","sha256":"hash","size_bytes":5,"created_at":"time","author_subject":"owner"},"object_key":"key"}"#,
    );
    pin::<DocumentView>(
        r#"{"id":"doc","owner_subject":"owner","title":"title","revision":7,"source_revision":5,"sha256":"hash","size_bytes":5,"created_at":"start","updated_at":"end","origin_agent_id":null,"access":"read"}"#,
    );
    pin::<DocumentSourceReservation>(
        r#"{"owner_hash":"owner","document_id":"doc","sha256":"hash","bytes":5}"#,
    );
    assert!(
        serde_json::from_str::<CreateDocumentComment>(r#"{"body":"comment","extra":true}"#)
            .is_err()
    );
    assert!(serde_json::from_str::<GrantDocument>(
        r#"{"expected_revision":8,"permission":"read","extra":true}"#
    )
    .is_err());
    assert!(
        serde_json::from_str::<UpdateDocument>(r#"{"expected_revision":8,"extra":true}"#).is_err()
    );
    assert!(serde_json::from_str::<CreateDocumentLink>(
        r#"{"expected_revision":8,"permission":"read","token":"key","extra":true}"#
    )
    .is_err());
    assert!(serde_json::from_str::<DocumentSourceReservation>(
        r#"{"owner_hash":"owner","document_id":"doc","sha256":"hash","bytes":5,"extra":true}"#
    )
    .is_err());
}

#[test]
fn share_names_are_optional_on_the_wire() {
    let mut grant = DocumentShareView {
        subject: "reader".into(),
        permission: DocumentPermission::Read,
        display_name: None,
    };
    assert_eq!(
        serde_json::to_string(&grant).unwrap(),
        r#"{"subject":"reader","permission":"read"}"#
    );
    grant.display_name = Some("Reader".into());
    assert_eq!(
        serde_json::to_string(&grant).unwrap(),
        r#"{"subject":"reader","permission":"read","display_name":"Reader"}"#
    );
}

#[test]
fn stored_edit_receipt_keeps_the_fingerprint_and_outcome_fields() {
    let stored = r#"{"fingerprint":"request","outcome":{"document":{"id":"doc","owner_subject":"owner","title":"Renamed","revision":7,"source_revision":5,"sha256":"hash","size_bytes":5,"created_at":"start","updated_at":"end","origin_agent_id":null,"access":"owner"}}}"#;
    pin::<DocumentReceipt>(stored);

    let future = stored.replacen('{', r#"{"future":true,"#, 1);
    let receipt: DocumentReceipt = serde_json::from_str(&future).unwrap();
    assert_eq!(serde_json::to_string(&receipt).unwrap(), stored);
    assert!(serde_json::from_str::<DocumentReceipt>(r#"{"fingerprint":"request"}"#).is_err());
}

#[test]
fn operation_receipts_keep_the_externally_tagged_commands() {
    let commands = [
        (
            Command::Update(UpdateDocument {
                expected_revision: 1,
                title: None,
                markdown: Some("body".into()),
            }),
            r#"{"Update":{"expected_revision":1,"title":null,"markdown":"body"}}"#,
        ),
        (
            Command::Grant(
                "reader".into(),
                GrantDocument {
                    expected_revision: 2,
                    permission: DocumentPermission::Read,
                },
            ),
            r#"{"Grant":["reader",{"expected_revision":2,"permission":"read"}]}"#,
        ),
        (
            Command::Revoke("reader".into(), 3),
            r#"{"Revoke":["reader",3]}"#,
        ),
        (
            Command::Link(CreateDocumentLink {
                expected_revision: 4,
                permission: DocumentPermission::Comment,
                token: "token".into(),
            }),
            r#"{"Link":{"expected_revision":4,"permission":"comment","token":"token"}}"#,
        ),
        (
            Command::RevokeLink("link".into(), 5),
            r#"{"RevokeLink":["link",5]}"#,
        ),
        (
            Command::Comment(CreateDocumentComment {
                body: "body".into(),
                document_revision: Some(1),
            }),
            r#"{"Comment":{"body":"body","document_revision":1}}"#,
        ),
        (
            Command::RemoveComment("comment".into(), 7),
            r#"{"RemoveComment":["comment",7]}"#,
        ),
    ];
    for (command, expected) in commands {
        assert_eq!(serde_json::to_string(&command).unwrap(), expected);
    }
}

#[test]
fn document_error_text_is_stable() {
    use DocumentError::*;
    let errors = [
        (AccountDeletionInProgress, "account deletion is in progress"),
        (ShareRecipientUnavailable, "share recipient is unavailable"),
        (
            InvalidShareRecipient,
            "Choose a CMA user with a valid recipient identifier",
        ),
        (
            RecipientDirectoryUnavailable,
            "Recipient lookup is temporarily unavailable. Try again.",
        ),
        (Invalid, "Document request is invalid"),
        (SourceTooLarge, "Document request is invalid"),
        (NotFound, "Document is unavailable to this caller"),
        (Conflict, "Document revision changed"),
        (
            IdempotencyConflict,
            "Idempotency key identifies another request",
        ),
        (Capacity, "Document capacity reached"),
        (
            QuotaExceeded(DocumentQuotaRefusal {
                document_count: false,
                retained_bytes: true,
                retained_objects: false,
            }),
            "Document capacity reached",
        ),
        (Unavailable, "Document storage is unavailable"),
        (Corrupt, "Document integrity verification failed"),
    ];
    for (error, text) in errors {
        assert_eq!(error.to_string(), text);
    }
}
