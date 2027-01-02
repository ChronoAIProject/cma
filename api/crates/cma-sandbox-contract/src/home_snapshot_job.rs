#[cfg(not(verus_keep_ghost))]
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_snapshot_job_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum HomeSnapshotExportJobPhase {
    Pending,
    Exporting,
    Ready,
    Failed,
}

impl HomeSnapshotExportJobPhase {
    /// A snapshot export can be used only after its Job is Ready.
    #[cfg_attr(verus_keep_ghost, verus_spec(ready =>
        ensures home_snapshot_job_ready(*self, ready)
    ))]
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }
}
