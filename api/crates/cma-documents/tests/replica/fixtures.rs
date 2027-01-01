use cma_documents::{
    document_artifacts::{
        CreateDocument, DocumentBlobStore, DocumentError, DocumentRecipientDirectory,
        DocumentService,
    },
    mongo_store::{MongoDocumentStore, QUOTA_COLLECTION},
};
use cma_types::{Authorization, Caller, Capability, PublicIdentity, StoreError, SubjectId};
use mongodb::{Client, Database};
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::Mutex;

pub(super) async fn database() -> Database {
    let uri =
        std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo replica set required");
    let database = Client::with_uri_str(uri)
        .await
        .unwrap()
        .database(&format!("cma_quota_test_{}", uuid::Uuid::new_v4().simple()));
    database.create_collection(QUOTA_COLLECTION).await.unwrap();
    database
}

pub(super) fn owner() -> Caller {
    Caller::new(
        SubjectId::new("owner"),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

pub(super) fn create() -> CreateDocument {
    CreateDocument {
        title: "Original".into(),
        markdown: "original".into(),
        origin_agent_id: None,
    }
}

#[derive(Default)]
pub(super) struct Blobs(Mutex<BTreeMap<String, Vec<u8>>>);

impl Blobs {
    pub(super) async fn is_empty(&self) -> bool {
        self.0.lock().await.is_empty()
    }

    pub(super) async fn contains_key(&self, key: &str) -> bool {
        self.0.lock().await.contains_key(key)
    }
}

pub(super) fn service(
    store: &MongoDocumentStore,
    blobs: Arc<dyn DocumentBlobStore>,
    quotas: bool,
) -> Arc<DocumentService> {
    DocumentService::with_storage_quota(
        Arc::new(store.clone()),
        blobs,
        false,
        Some(Arc::new(store.quota(quotas))),
    )
}

#[async_trait::async_trait]
impl DocumentBlobStore for Blobs {
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), DocumentError> {
        let mut rows = self.0.lock().await;
        if rows.get(key).is_some_and(|value| value != &bytes) {
            return Err(DocumentError::Corrupt);
        }
        rows.insert(key.into(), bytes);
        Ok(())
    }

    async fn get(&self, key: &str) -> Result<Vec<u8>, DocumentError> {
        self.0
            .lock()
            .await
            .get(key)
            .cloned()
            .ok_or(DocumentError::Unavailable)
    }
}

pub(super) fn recipient_directory(subject: &str) -> Arc<dyn DocumentRecipientDirectory> {
    Arc::new(Recipient(SubjectId::new(subject)))
}

struct Recipient(SubjectId);

#[async_trait::async_trait]
impl DocumentRecipientDirectory for Recipient {
    async fn display_names(
        &self,
        subjects: &[SubjectId],
    ) -> Result<BTreeMap<String, String>, StoreError> {
        Ok(subjects
            .iter()
            .filter(|subject| **subject == self.0)
            .map(|subject| (subject.to_string(), format!("Name {subject}")))
            .collect())
    }

    async fn exact_user(&self, subject: &SubjectId) -> Result<Option<PublicIdentity>, StoreError> {
        Ok((subject == &self.0).then(|| PublicIdentity {
            subject: subject.clone(),
            display_name: Some(format!("Name {subject}")),
            avatar_url: None,
        }))
    }

    async fn share_recipients(&self, _: &str) -> Result<Vec<PublicIdentity>, StoreError> {
        panic!("document listing fixture only performs exact recipient lookups")
    }
}
