use super::*;
use crate::{
    account_deletion::{AccountDeletionError, AccountStanding},
    Authorization, Caller, Capability, SubjectId, UserDirectory,
};
use std::sync::{atomic::Ordering, Arc};

struct DeletedRecipient;
#[async_trait::async_trait]
impl AccountStanding for DeletedRecipient {
    async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(subject.as_str() == "Recipient-Deleted")
    }
}

fn caller(subject: &str) -> Caller {
    Caller::new(
        SubjectId::new(subject),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

const RECIPIENTS: &[&str] = &["owner", "Recipient-A", "Recipient-Deleted"];

async fn fixture(
    subjects: &[&str],
) -> (
    Arc<DocumentService>,
    Arc<memory::MemoryDocuments>,
    Arc<memory::MemoryRecipientDirectory>,
    DocumentView,
) {
    let rows = Arc::new(memory::MemoryDocuments::default());
    let directory = memory::MemoryRecipientDirectory::new(subjects);
    let service = DocumentService::new(
        rows.clone(),
        Arc::new(memory::MemoryDocumentBlobs::default()),
    )
    .with_account_standing(Arc::new(DeletedRecipient))
    .with_directory(UserDirectory::new(directory.clone()));
    let document = service
        .create(
            &caller("owner"),
            "create",
            CreateDocument {
                title: "Notes".into(),
                markdown: "# Notes".into(),
                origin_agent_id: None,
            },
        )
        .await
        .unwrap();
    (service, rows, directory, document)
}

fn command() -> GrantDocument {
    GrantDocument {
        expected_revision: 1,
        permission: DocumentPermission::Read,
    }
}

#[tokio::test]
async fn owner_selects_an_exact_registered_recipient_and_replays_the_grant_during_outage() {
    let (service, rows, directory, document) = fixture(RECIPIENTS).await;
    let owner = caller("owner");
    assert_eq!(
        service
            .share_recipients(&owner, &document.id, "Recipient")
            .await
            .unwrap(),
        vec![DocumentShareRecipient {
            subject: SubjectId::new("Recipient-A"),
            display_name: Some("Name Recipient-A".into()),
        }],
    );
    assert!(service
        .share_recipients(&owner, &document.id, "owner")
        .await
        .unwrap()
        .is_empty());
    assert!(service
        .share_recipients(&owner, &document.id, "R")
        .await
        .unwrap()
        .is_empty());
    let granted = service
        .grant(&owner, &document.id, "grant", "Recipient-A", command())
        .await
        .unwrap();
    directory.unavailable.store(true, Ordering::SeqCst);
    assert_eq!(
        service
            .grant(&owner, &document.id, "grant", "Recipient-A", command())
            .await,
        Ok(granted.clone()),
    );
    assert_eq!(
        service
            .share_recipients(&caller("Recipient-A"), &document.id, "Recipient")
            .await,
        Err(DocumentError::NotFound),
    );
    let stored = rows.get(&document.id).await.unwrap().unwrap();
    assert_eq!(stored.metadata.revision, 2);
    assert_eq!(stored.metadata, granted);
    assert_eq!(stored.receipts.len(), 1);
    assert_eq!(stored.shares.len(), 1);
    assert_eq!(stored.shares[0].subject, "Recipient-A");
    assert_eq!(
        service
            .list(&caller("Recipient-A"), &DocumentQuery::default())
            .await
            .unwrap()
            .items
            .len(),
        1,
    );
}

#[tokio::test]
async fn share_inventory_resolves_names_at_read_time_for_the_owner() {
    let (service, rows, directory, document) = fixture(RECIPIENTS).await;
    let owner = caller("owner");
    service
        .grant(&owner, &document.id, "grant", "Recipient-A", command())
        .await
        .unwrap();
    let stored = rows.get(&document.id).await.unwrap().unwrap().shares;
    assert_eq!(
        serde_json::to_value(&stored).unwrap(),
        serde_json::json!([{ "subject": "Recipient-A", "permission": "read" }])
    );

    let reopened = DocumentService::new(
        rows.clone(),
        Arc::new(memory::MemoryDocumentBlobs::default()),
    )
    .with_directory(UserDirectory::new(directory.clone()));
    let named = reopened.shares(&owner, &document.id).await.unwrap();
    assert_eq!(named[0].grant, stored[0]);
    assert_eq!(named[0].display_name.as_deref(), Some("Name Recipient-A"));
    assert_eq!(
        reopened.shares(&caller("Recipient-A"), &document.id).await,
        Err(DocumentError::NotFound)
    );

    directory.unavailable.store(true, Ordering::SeqCst);
    let without_directory = reopened.shares(&owner, &document.id).await.unwrap();
    assert_eq!(without_directory[0].grant, stored[0]);
    assert_eq!(without_directory[0].display_name, None);

    let unregistered = DocumentService::new(
        rows.clone(),
        Arc::new(memory::MemoryDocumentBlobs::default()),
    )
    .with_directory(memory::recipient_directory(&[]));
    assert_eq!(
        unregistered.shares(&owner, &document.id).await.unwrap(),
        without_directory
    );

    let admitted = DocumentService::new(
        rows.clone(),
        Arc::new(memory::MemoryDocumentBlobs::default()),
    )
    .with_directory(memory::recipient_directory(RECIPIENTS));
    admitted
        .grant(
            &owner,
            &document.id,
            "second-grant",
            "Recipient-Deleted",
            GrantDocument {
                expected_revision: 2,
                permission: DocumentPermission::Comment,
            },
        )
        .await
        .unwrap();
    directory.unavailable.store(false, Ordering::SeqCst);
    let grants = service.shares(&owner, &document.id).await.unwrap();
    assert_eq!(grants.len(), 2);
    assert_eq!(grants[0].display_name.as_deref(), Some("Name Recipient-A"));
    assert_eq!(grants[1].grant.subject, "Recipient-Deleted");
    assert_eq!(grants[1].grant.permission, DocumentPermission::Comment);
    assert_eq!(grants[1].display_name, None);
}

#[tokio::test]
async fn exact_resolution_handles_short_long_and_lower_ranked_subjects() {
    let long = "L".repeat(255);
    let mut crowded: Vec<_> = (0..20).map(|index| format!("Target-{index}")).collect();
    crowded.extend([
        "Target".into(),
        "Q".into(),
        long.clone(),
        "Recipient-Deleted".into(),
    ]);
    let subjects: Vec<_> = crowded.iter().map(String::as_str).collect();
    let (service, rows, directory, document) = fixture(&subjects).await;
    let owner = caller("owner");
    let fuzzy = UserDirectory::new(directory)
        .share_recipients("Target")
        .await
        .unwrap();
    assert_eq!(fuzzy.len(), 20);
    assert!(!fuzzy
        .iter()
        .any(|person| person.subject.as_str() == "Target"));
    for subject in ["Target", "Q", long.as_str()] {
        assert_eq!(
            service
                .share_recipients(&owner, &document.id, subject)
                .await
                .unwrap(),
            vec![DocumentShareRecipient {
                subject: SubjectId::new(subject),
                display_name: Some(format!("Name {subject}")),
            }],
        );
    }
    for subject in ["q", "Unregistered", "Recipient-Deleted"] {
        assert!(service
            .share_recipients(&owner, &document.id, subject)
            .await
            .unwrap()
            .is_empty());
    }
    assert_eq!(
        service
            .share_recipients(&caller("unrelated"), &document.id, "Q")
            .await,
        Err(DocumentError::NotFound),
    );
    assert_eq!(
        rows.get(&document.id)
            .await
            .unwrap()
            .unwrap()
            .metadata
            .revision,
        1
    );
    assert!(service
        .shares(&owner, &document.id)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn refused_recipients_leave_the_aggregate_and_inventory_unchanged() {
    let (service, rows, directory, document) = fixture(RECIPIENTS).await;
    let owner = caller("owner");
    let before = serde_json::to_value(rows.get(&document.id).await.unwrap()).unwrap();
    for (subject, expected) in [
        (" Recipient-A", DocumentError::InvalidShareRecipient),
        ("受信人", DocumentError::InvalidShareRecipient),
        ("owner", DocumentError::InvalidShareRecipient),
        (
            "missing.recipient@example.test",
            DocumentError::ShareRecipientUnavailable,
        ),
        ("Unregistered", DocumentError::ShareRecipientUnavailable),
        ("recipient-a", DocumentError::ShareRecipientUnavailable),
        (
            "Recipient-Deleted",
            DocumentError::ShareRecipientUnavailable,
        ),
    ] {
        assert_eq!(
            service
                .grant(&owner, &document.id, "grant", subject, command())
                .await,
            Err(expected),
        );
        assert_eq!(
            serde_json::to_value(rows.get(&document.id).await.unwrap()).unwrap(),
            before
        );
        let listing = service
            .list(
                &caller(subject.trim()),
                &DocumentQuery {
                    scope: Some("shared".into()),
                    ..Default::default()
                },
            )
            .await;
        if subject == "Recipient-Deleted" {
            assert!(matches!(
                listing,
                Err(DocumentError::AccountDeletionInProgress)
            ));
        } else {
            assert!(listing.unwrap().items.is_empty());
        }
    }
    directory.unavailable.store(true, Ordering::SeqCst);
    assert_eq!(
        service
            .grant(&owner, &document.id, "grant", "Recipient-A", command())
            .await,
        Err(DocumentError::RecipientDirectoryUnavailable),
    );
    assert_eq!(
        service
            .grant(
                &caller("unrelated"),
                &document.id,
                "grant",
                "Recipient-A",
                command()
            )
            .await,
        Err(DocumentError::NotFound),
    );
    assert_eq!(
        serde_json::to_value(rows.get(&document.id).await.unwrap()).unwrap(),
        before
    );
    assert!(service
        .shares(&owner, &document.id)
        .await
        .unwrap()
        .is_empty());
    directory.unavailable.store(false, Ordering::SeqCst);
    assert!(service
        .grant(&owner, &document.id, "grant", "Recipient-A", command())
        .await
        .is_ok());
}
