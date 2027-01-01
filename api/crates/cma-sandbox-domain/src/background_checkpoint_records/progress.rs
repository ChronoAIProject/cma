//! Persisted background checkpoint progress and exact ordinary-save equality.

use cma_runtime_wire::home_snapshot::HomeSnapshotObservation;
use cma_runtime_wire::home_snapshot_equality::{same_snapshot_export, same_snapshot_observation};
use cma_runtime_wire::home_snapshot_export::HomeSnapshotExportReceipt;
use cma_sandbox_contract::home_snapshot_equality::{same_snapshot_job, same_snapshot_view};
use cma_sandbox_contract::home_snapshot_job::{HomeSnapshotExportJobObservation, HomeSnapshotExportJobPhase};
use cma_sandbox_contract::home_snapshot_view::HomeSnapshotViewObservation;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("progress_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxBackgroundCheckpointProgress {
    pub snapshot: Option<HomeSnapshotObservation>,
    pub view: Option<HomeSnapshotViewObservation>,
    pub job: Option<HomeSnapshotExportJobObservation>,
    pub uploaded: Option<HomeSnapshotExportReceipt>,
    pub published: bool,
    pub cancelled: bool,
}

impl PartialEq for SandboxBackgroundCheckpointProgress {
    // formal: core — Compare all retained checkpoints and both completion flags. | background_checkpoint_records::progress::same_background_checkpoint_progress
    fn eq(&self, other: &Self) -> bool {
        same_background_checkpoint_progress(self, other)
    }
}

/// Compare every original progress observation and both terminal flags.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures background_checkpoint_progress_equality_rule(left, right, equal)))]
pub fn same_background_checkpoint_progress(
    left: &SandboxBackgroundCheckpointProgress,
    right: &SandboxBackgroundCheckpointProgress,
) -> bool {
    left.published == right.published
        && left.cancelled == right.cancelled
        && match (&left.snapshot, &right.snapshot) {
            (Some(left), Some(right)) => same_snapshot_observation(left, right),
            (None, None) => true,
            _ => false,
        }
        && match (&left.view, &right.view) {
            (Some(left), Some(right)) => same_snapshot_view(left, right),
            (None, None) => true,
            _ => false,
        }
        && match (&left.job, &right.job) {
            (Some(left), Some(right)) => same_snapshot_job(left, right),
            (None, None) => true,
            _ => false,
        }
        && match (&left.uploaded, &right.uploaded) {
            (Some(left), Some(right)) => same_snapshot_export(left, right),
            (None, None) => true,
            _ => false,
        }
}

/// Render the highest public phase supported by the retained progress.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures background_checkpoint_phase_rule(progress, label)))]
pub fn background_checkpoint_phase(progress: &SandboxBackgroundCheckpointProgress) -> &'static str {
    if progress.cancelled {
        "cancelled"
    } else if progress.published {
        "saved"
    } else if progress.uploaded.is_some() {
        "finishing"
    } else if let Some(job) = &progress.job {
        match job.phase {
            HomeSnapshotExportJobPhase::Ready => "uploading",
            _ => "exporting",
        }
    } else if matches!(&progress.snapshot, Some(snapshot) if snapshot.ready) {
        "preparing_export"
    } else {
        "capturing"
    }
}
