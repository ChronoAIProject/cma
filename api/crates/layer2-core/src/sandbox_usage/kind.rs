#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageEventKind {
    Created,
    Started,
    Paused,
    Resumed,
    Terminated,
    ResourcesChanged,
    StateChanged,
    Checkpoint,
    /// Existing Sandbox: only observations from this point are accounted.
    Baseline,
}
