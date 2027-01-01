//! The receipt's durable effect progress, committed with its receipt transition.
use super::super::{Cursor, DrainReceipt};
use super::unavailable;
use crate::store::account_deletions::PROGRESS;
use layer2_core::account_deletion::{AccountDeletion, ErasureCheckpoint, ErasureFailure};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    Database,
};
use std::collections::BTreeMap;

/// Progress of one receipt across bounded runs. Identity-bearing: the
/// completing transaction deletes it.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Checkpoint {
    /// The record engine's resumable cursor, including its drain window.
    pub cursor: Cursor,
    /// The owner's pre-erasure Sandbox IDs, sorted.
    pub sandbox_ids: Vec<String>,
    /// Record counts confirmed by acknowledged batches.
    pub counts: BTreeMap<String, u64>,
    /// Mint operations the owner's Sandboxes retained, captured before their
    /// records are erased so the final provider check can still match them.
    pub mint_operations: Vec<String>,
    /// The qualification governing the current drain window.
    pub qualification: Option<Qualification>,
    /// Every Home attachment of the owner's Sandboxes, retained so that exact
    /// allocation absence is still provable after their rows are erased.
    pub homes: Vec<layer3_adapter::HomeVolumeAttachment>,
    /// The drain that governed the record step, once it completed.
    pub drain: Option<DrainReceipt>,
}

/// The complete evidence and effective bound a drain window was opened under.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Qualification {
    /// Absent in a checkpoint written before the full identity was recorded;
    /// such a window never matches, so its drain restarts.
    #[serde(default)]
    pub record: Option<super::super::qualification_record::Identity>,
    pub effective_bound_secs: u64,
}

impl Checkpoint {
    /// Raw BSON, so resume keys keep their exact BSON types across runs.
    pub(super) fn encode(&self) -> ErasureCheckpoint {
        use base64::Engine as _;
        let bytes = mongodb::bson::serialize_to_vec(self).expect("a checkpoint always serializes");
        ErasureCheckpoint(base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    pub(super) fn decode(encoded: &str) -> Option<Self> {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .ok()?;
        mongodb::bson::deserialize_from_slice(&bytes).ok()
    }
}

/// Start a fresh records scan while retaining all acknowledged work and identities.
pub(in crate::store) fn recheck_records_checkpoint(
    encoded: &str,
) -> Result<ErasureCheckpoint, layer2_core::account_deletion::AccountDeletionError> {
    let mut checkpoint = Checkpoint::decode(encoded)
        .ok_or(layer2_core::account_deletion::AccountDeletionError::Invalid)?;
    checkpoint.cursor.restart_for_recheck();
    checkpoint.qualification = None;
    checkpoint.drain = None;
    Ok(checkpoint.encode())
}

/// The last checkpoint committed before this claim. Its receipt revision must
/// precede the claimed one: the claim itself is a later receipt write.
pub(super) async fn load(
    db: &Database,
    deletion: &AccountDeletion,
) -> Result<Checkpoint, ErasureFailure> {
    let row = db
        .collection::<Document>(PROGRESS)
        .find_one(doc! {"_id": deletion.id.as_str()})
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|_| unavailable())?;
    let Some(row) = row else {
        return Ok(Checkpoint::default());
    };
    let committed = row
        .get_i64("receipt_revision")
        .ok()
        .and_then(|revision| u64::try_from(revision).ok())
        .ok_or_else(unavailable)?;
    if committed >= deletion.revision {
        return Err(unavailable());
    }
    row.get_str("checkpoint")
        .ok()
        .and_then(Checkpoint::decode)
        .ok_or_else(unavailable)
}
