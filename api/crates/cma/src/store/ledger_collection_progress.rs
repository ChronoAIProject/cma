//! Bind the ledger progress marker to the application's Sandbox rows.
use cma_core_store::ledger_collection_progress as shared;
use layer2_core::{
    sandbox::store::{
        ledger_collection::{
            LedgerCollectionStore, LedgerCollectorMutation, LedgerCollectorProgressV1,
        },
        SandboxStoreError,
    },
    SandboxId,
};
use mongodb::bson::Document;

use super::{
    account_erasure::sandbox_claims, sandbox_mongo::MongoSandboxStore, sandboxes::read_sandbox,
    work_schema::query,
};

pub(super) use shared::MARKER;

// formal: no decision — Read the hold with the application's Sandbox decoder.
pub(super) fn retention_required(document: &Document) -> Result<bool, SandboxStoreError> {
    shared::retention_required(document, read_sandbox)
}

#[async_trait::async_trait]
impl LedgerCollectionStore for MongoSandboxStore {
    // formal: no decision — Forward the read.
    async fn ledger_collection_progress(
        &self,
        sandbox: &SandboxId,
    ) -> Result<Option<LedgerCollectorProgressV1>, SandboxStoreError> {
        shared::progress(&self.sandboxes, read_sandbox, sandbox).await
    }

    // formal: no decision — Forward the hold.
    async fn retain_ledger_collection(
        &self,
        sandbox: &SandboxId,
        expected_sandbox_revision: u64,
        initial: LedgerCollectorProgressV1,
    ) -> Result<(), SandboxStoreError> {
        shared::retain(
            &self.sandboxes,
            read_sandbox,
            [query, sandbox_claims::without_claim],
            sandbox,
            expected_sandbox_revision,
            initial,
        )
        .await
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
            &self.sandboxes,
            read_sandbox,
            query,
            sandbox,
            expected_sandbox_revision,
            expected_progress_revision,
            mutation,
        )
        .await
    }
}
