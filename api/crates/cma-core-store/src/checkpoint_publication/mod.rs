//! Checkpoint records and their verification from one committed snapshot.

use cma_kit_mongo::signed;
use layer2_core::{
    sandbox::{
        store::{sandbox_content_matches, SandboxCheckpointMutation, SandboxStoreError},
        Sandbox, SandboxCheckpointRef,
    },
    SandboxId,
};
use mongodb::{
    bson::{doc, Document, Timestamp},
    options::ReadConcern,
    Client, ClientSession, Collection,
};
use serde::{Deserialize, Serialize};

use crate::{home_backups::discovery::SandboxReader, DOCUMENT_SCHEMA_VERSION};

pub mod rules;

use rules::{checkpoint_publication_confirmed, checkpoint_schema_known};

/// One stored checkpoint record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointDoc {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    sandbox_id: String,
    sandbox_revision: i64,
    sealed_at: String,
    pub record: SandboxCheckpointRef,
}

// formal: no decision — Join the Sandbox and its twenty digit revision.
pub fn checkpoint_id(sandbox_id: &SandboxId, revision: u64) -> String {
    format!("{}:{revision:020}", sandbox_id.as_str())
}

// formal: core — Store a checkpoint under its Sandbox revision and refuse a revision that MongoDB cannot hold. | cma_kit_mongo::integer::signed_value
pub fn checkpoint_document(
    sandbox_id: &SandboxId,
    sandbox_revision: u64,
    checkpoint: &SandboxCheckpointRef,
) -> Result<Document, SandboxStoreError> {
    mongodb::bson::serialize_to_document(&CheckpointDoc {
        id: checkpoint_id(sandbox_id, sandbox_revision),
        document_schema_version: DOCUMENT_SCHEMA_VERSION,
        sandbox_id: sandbox_id.0.clone(),
        sandbox_revision: signed(sandbox_revision, "checkpoint sandbox revision")
            .map_err(SandboxStoreError::Corrupt)?,
        sealed_at: checkpoint.sealed_at.clone(),
        record: checkpoint.clone(),
    })
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

// formal: core — Decode a checkpoint record and refuse an unknown schema. | checkpoint_publication::rules::checkpoint_schema_known
pub fn read_checkpoint(document: Document) -> Result<CheckpointDoc, SandboxStoreError> {
    let checkpoint: CheckpointDoc = mongodb::bson::deserialize_from_document(document)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if !checkpoint_schema_known(checkpoint.document_schema_version) {
        return Err(SandboxStoreError::Corrupt(format!(
            "unsupported checkpoint schema version {}",
            checkpoint.document_schema_version
        )));
    }
    Ok(checkpoint)
}

/// What a publication wrote.
pub struct PublicationReceipt {
    pub sandbox: Sandbox,
    pub checkpoint: SandboxCheckpointRef,
}

/// Where a publication can be read back.
pub struct PublicationRows<'a> {
    pub client: &'a Client,
    pub sandboxes: &'a Collection<Document>,
    pub checkpoints: &'a Collection<Document>,
    /// The application's reader of one Sandbox row.
    pub read_sandbox: SandboxReader,
}

impl PublicationRows<'_> {
    /// Verify a publication whose commit has no known result.
    // formal: no decision — Read the receipt from the snapshot of the unknown commit.
    pub async fn reconcile_after_unknown(
        &self,
        receipt: &PublicationReceipt,
        snapshot_time: Timestamp,
    ) -> Result<bool, SandboxStoreError> {
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .snapshot_time(snapshot_time)
            .await
            .map_err(unavailable)?;
        self.reconcile_receipt(receipt, &mut session).await
    }

    /// Verify whether an earlier attempt already published this checkpoint.
    // formal: no decision — Read the wanted publication from a current snapshot.
    pub async fn reconcile_publication(
        &self,
        mutation: &SandboxCheckpointMutation,
    ) -> Result<bool, SandboxStoreError> {
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        self.reconcile_receipt(
            &PublicationReceipt {
                sandbox: mutation.sandbox.clone(),
                checkpoint: mutation.checkpoint.clone(),
            },
            &mut session,
        )
        .await
    }

    // formal: core — Read the Sandbox and its checkpoint from one snapshot and compare both with the receipt. | checkpoint_publication::rules::checkpoint_publication_confirmed
    async fn reconcile_receipt(
        &self,
        receipt: &PublicationReceipt,
        session: &mut ClientSession,
    ) -> Result<bool, SandboxStoreError> {
        let stored_sandbox = self
            .sandboxes
            .find_one(doc! { "_id": receipt.sandbox.id.as_str() })
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await
            .map_err(unavailable)?
            .as_ref()
            .map(self.read_sandbox)
            .transpose()?;
        let stored_checkpoint = self
            .checkpoints
            .find_one(doc! {
                "_id": checkpoint_id(&receipt.sandbox.id, receipt.sandbox.revision)
            })
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await
            .map_err(unavailable)?
            .map(read_checkpoint)
            .transpose()?;
        Ok(publication_matches(
            receipt,
            stored_sandbox.as_ref(),
            stored_checkpoint.as_ref(),
        ))
    }
}

/// Compare the stored rows with what a publication wrote.
// formal: core — Compare the stored Sandbox and the stored checkpoint with the receipt. | checkpoint_publication::rules::checkpoint_publication_confirmed
pub fn publication_matches(
    receipt: &PublicationReceipt,
    sandbox: Option<&Sandbox>,
    checkpoint: Option<&CheckpointDoc>,
) -> bool {
    checkpoint_publication_confirmed(
        sandbox_content_matches(sandbox, &receipt.sandbox),
        checkpoint.map(|stored| stored.record == receipt.checkpoint),
    )
}

// formal: no decision — Report a driver error by its text.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
