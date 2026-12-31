//! Bind the ledger progress marker to the application's Sandbox rows.
use cma_core_store::ledger_collection_progress::{self as shared, LedgerParents};
use layer2_core::{
    sandbox::{
        store::{
            ledger_collection::{
                LedgerCollectionStore, LedgerCollectorMutation, LedgerCollectorProgressV1,
            },
            SandboxStoreError,
        },
        Sandbox,
    },
    SandboxId,
};
use mongodb::{bson::Document, Collection};

use super::{account_erasure::sandbox_claims, sandbox_mongo::MongoSandboxStore, sandboxes};

pub(super) use shared::MARKER;

// formal: no decision — Read the hold with the application's Sandbox decoder.
pub(super) fn retention_required(document: &Document) -> Result<bool, SandboxStoreError> {
    shared::retention_required::<MongoSandboxStore>(document)
}

impl LedgerParents for MongoSandboxStore {
    // formal: no decision — Return the Sandbox collection.
    fn sandboxes(&self) -> &Collection<Document> {
        &self.sandboxes
    }

    // formal: no decision — Forward to the validated Sandbox decoder.
    fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError> {
        sandboxes::read_sandbox(document)
    }

    // formal: no decision — Forward to the envelope query.
    fn query(filter: Document) -> Document {
        super::work_schema::query(filter)
    }

    // formal: no decision — Forward to the account erasure fence.
    fn without_claim(filter: Document) -> Document {
        sandbox_claims::without_claim(filter)
    }
}

#[async_trait::async_trait]
impl LedgerCollectionStore for MongoSandboxStore {
    // formal: no decision — Forward the read.
    async fn ledger_collection_progress(
        &self,
        sandbox: &SandboxId,
    ) -> Result<Option<LedgerCollectorProgressV1>, SandboxStoreError> {
        shared::progress(self, sandbox).await
    }

    // formal: no decision — Forward the hold.
    async fn retain_ledger_collection(
        &self,
        sandbox: &SandboxId,
        expected_sandbox_revision: u64,
        initial: LedgerCollectorProgressV1,
    ) -> Result<(), SandboxStoreError> {
        shared::retain(self, sandbox, expected_sandbox_revision, initial).await
    }

    // formal: no decision — Forward the update.
    async fn update_ledger_collection(
        &self,
        sandbox: &SandboxId,
        expected_sandbox_revision: u64,
        expected_progress_revision: u64,
        mutation: LedgerCollectorMutation,
    ) -> Result<LedgerCollectorProgressV1, SandboxStoreError> {
        shared::update(
            self,
            sandbox,
            expected_sandbox_revision,
            expected_progress_revision,
            mutation,
        )
        .await
    }
}
