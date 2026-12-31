#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_snapshot_capture_progress_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CaptureProgress {
    RecheckSource { reject_prior_ready: bool },
    BoundaryChanged,
    ReadyLost,
    Stable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(progress => ensures
    snapshot_capture_progress_rule(previous_stamp, observed_stamp, previously_ready, observed_ready, progress)
))]
pub fn snapshot_capture_progress(
    previous_stamp: Option<&str>,
    observed_stamp: Option<&str>,
    previously_ready: bool,
    observed_ready: bool,
) -> CaptureProgress {
    if previous_stamp.is_none() {
        CaptureProgress::RecheckSource { reject_prior_ready: previously_ready }
    } else if previous_stamp != observed_stamp {
        CaptureProgress::BoundaryChanged
    } else if previously_ready && !observed_ready {
        CaptureProgress::ReadyLost
    } else {
        CaptureProgress::Stable
    }
}
