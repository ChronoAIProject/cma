//! The receipt's durable effect progress, committed with its receipt transition.
use super::super::{
    barrier_rules::{drain_window_matches, DrainWindow, DrainWindowEvidence},
    executor_checkpoint_rules::{
        checkpoint_read, checkpoint_resume, CheckpointRead, CheckpointResume,
    },
    Cursor, DrainReceipt,
};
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
#[derive(Debug, Clone, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Qualification {
    /// Absent in a checkpoint written before the full identity was recorded;
    /// such a window never matches, so its drain restarts.
    #[serde(default)]
    pub record: Option<super::super::qualification_record::Identity>,
    pub effective_bound_secs: u64,
}

impl Qualification {
    // formal: no decision — Borrow the exact checkpoint evidence fields and its effective bound for the comparison.
    fn window(&self) -> DrainWindow<'_> {
        DrainWindow {
            record: self.record.as_ref().map(|record| DrainWindowEvidence {
                cohort: &record.writer_cohort,
                evidence: &record.evidence_sha256,
                lifetime: record.qualified_lifetime_secs,
                finality: record.finality_secs,
                execution: record.execution_erasure_sha256.as_deref(),
                sandbox: record.sandbox_claims_sha256.as_deref(),
            }),
            bound: self.effective_bound_secs,
        }
    }
}

impl PartialEq for Qualification {
    // formal: core — Compare the complete saved and current qualifications for the existing checkpoint restart. | Retained cursor | Pass every original evidence field and the effective bound to the checked comparison. | store::account_erasure::barrier_rules::drain_window_matches
    fn eq(&self, current: &Self) -> bool {
        drain_window_matches(self.window(), current.window())
    }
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
// formal: core — Read and resume only an earlier durable checkpoint for this receipt. | MongoDB | Use the checked majority-read plan and forward the observed row and current claim revision to the resume rule. | store::account_erasure::executor_checkpoint_rules::checkpoint_resume
pub(super) async fn load(
    db: &Database,
    deletion: &AccountDeletion,
) -> Result<Checkpoint, ErasureFailure> {
    let plan = checkpoint_read(deletion.id.as_str());
    let (field, id) = plan.receipt;
    let row = db
        .collection::<Document>(PROGRESS)
        .find_one(doc! {(field): id})
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|_| unavailable())?;
    resume_row(&plan, row.as_ref(), deletion.revision)
}

// formal: core — Decode only the payload chosen by the checked resume rule. | BSON | Preserve row absence separately from a present row with a malformed revision or payload. | store::account_erasure::executor_checkpoint_rules::checkpoint_resume
fn resume_row(
    plan: &CheckpointRead<'_>,
    row: Option<&Document>,
    claimed: u64,
) -> Result<Checkpoint, ErasureFailure> {
    let observed = row.map(|row| {
        (
            row.get_i64(plan.revision_field).ok(),
            row.get_str(plan.payload_field).ok(),
        )
    });
    match checkpoint_resume(observed, claimed) {
        CheckpointResume::Empty => Ok(Checkpoint::default()),
        CheckpointResume::Unavailable => Err(unavailable()),
        CheckpointResume::Decode(encoded) => Checkpoint::decode(encoded).ok_or_else(unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::account_erasure::qualification_record::Identity;
    use mongodb::bson::DateTime;

    #[test]
    fn executor_checkpoint_requires_a_predecessor() {
        let plan = checkpoint_read("fixture-receipt");
        assert_eq!(plan.receipt, ("_id", "fixture-receipt"));
        assert!(resume_row(&plan, None, 7).unwrap().counts.is_empty());
        let saved = Checkpoint {
            counts: BTreeMap::from([("fixture-collection".into(), 5)]),
            ..Checkpoint::default()
        };
        let encoded = saved.encode().0;
        let row = doc! {"receipt_revision": 6_i64, "checkpoint": &encoded};
        assert_eq!(
            resume_row(&plan, Some(&row), 7).unwrap().counts,
            saved.counts
        );
        for refused in [
            doc! {"receipt_revision": 6_i32, "checkpoint": &encoded},
            doc! {"receipt_revision": -1_i64, "checkpoint": &encoded},
            doc! {"receipt_revision": 7_i64, "checkpoint": &encoded},
            doc! {"receipt_revision": 8_i64, "checkpoint": &encoded},
            doc! {"checkpoint": &encoded},
            doc! {"receipt_revision": 6_i64},
            doc! {"receipt_revision": 6_i64, "checkpoint": "*"},
        ] {
            assert_eq!(
                resume_row(&plan, Some(&refused), 7).unwrap_err(),
                unavailable()
            );
        }
    }

    #[test]
    fn saved_qualification_requires_every_field() {
        let current = Qualification {
            record: Some(Identity {
                writer_cohort: "fixture/db".into(),
                evidence_sha256: "01".repeat(32),
                qualified_lifetime_secs: 60,
                finality_secs: 120,
                execution_erasure_sha256: Some("02".repeat(32)),
                sandbox_claims_sha256: Some("03".repeat(32)),
            }),
            effective_bound_secs: 120,
        };
        let saved: Qualification = mongodb::bson::deserialize_from_document(
            mongodb::bson::serialize_to_document(&current).unwrap(),
        )
        .unwrap();
        assert_eq!(Some(&saved), Some(&current));
        let changes: [fn(&mut Identity); 6] = [
            |record| record.writer_cohort.push_str("-other"),
            |record| record.evidence_sha256 = "ff".repeat(32),
            |record| record.qualified_lifetime_secs += 1,
            |record| record.finality_secs += 1,
            |record| record.execution_erasure_sha256 = None,
            |record| record.sandbox_claims_sha256 = Some("fe".repeat(32)),
        ];
        for change in changes {
            let mut different = saved.clone();
            change(different.record.as_mut().unwrap());
            assert_ne!(Some(&different), Some(&current));
        }
        let mut different = saved.clone();
        different.effective_bound_secs += 1;
        assert_ne!(Some(&different), Some(&current));
        let legacy: Qualification = mongodb::bson::deserialize_from_document(doc! {
            "effective_bound_secs": 120_i64,
        })
        .unwrap();
        assert_ne!(Some(&legacy), Some(&current));
    }

    #[test]
    fn completed_drain_receipt_uses_saved_observations() {
        let mut cursor = Cursor {
            drain_started: Some(DateTime::from_millis(5)),
            drain_seconds: Some(2),
            drain_reached: Some(DateTime::from_millis(2_040)),
            ..Cursor::default()
        };
        assert_eq!(cursor.drain_receipt(), None);
        cursor.drain_complete = true;
        let receipt = cursor.drain_receipt().unwrap();
        assert_eq!(
            mongodb::bson::serialize_to_document(&receipt).unwrap(),
            doc! {
                "started_at_ms": 5_i64,
                "deadline_at_ms": 2_005_i64,
                "reached_at_ms": 2_040_i64,
                "qualified_ms": 2_000_i64,
            }
        );
        cursor.drain_started = Some(DateTime::from_millis(i64::MAX - 1_999));
        assert_eq!(cursor.drain_receipt(), None);
        cursor.drain_started = Some(DateTime::from_millis(5));
        cursor.drain_reached = None;
        assert_eq!(cursor.drain_receipt(), None);
    }
}
