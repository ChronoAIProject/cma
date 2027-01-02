//! Custody and progress rules for a retained background checkpoint.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("background_checkpoint_validation_spec.rs");

/// Match the original Sandbox and capture identity within the reserved epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == background_capture_owner_rule(home, sandbox, epoch, high_water, capture, expected)
))]
pub fn background_capture_owner(
    home: &str,
    sandbox: &str,
    epoch: u64,
    high_water: u64,
    capture: &str,
    expected: &str,
) -> bool {
    home == sandbox && epoch <= high_water && capture == expected
}

/// Work and optional lease timestamps must parse, and a held fence must precede the next fence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == background_capture_work_rule(started, ready, next_fence, lease)
))]
pub fn background_capture_work(
    started: Option<u64>,
    ready: Option<u64>,
    next_fence: u64,
    lease: Option<(&str, u64, Option<u64>)>,
) -> bool {
    started.is_some()
        && next_fence != 0
        && ready.is_some()
        && match lease {
            Some((holder, fence, expires)) => {
                cma_types::nonblank(holder) && fence != 0 && fence < next_fence && expires.is_some()
            }
            None => true,
        }
}

/// A background checkpoint keeps the original positive runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures background_capture_generation_rule(generation, selected)
))]
pub fn background_capture_generation(generation: Option<u64>) -> Option<u64> {
    match generation {
        Some(value) if value > 0 => Some(value),
        _ => None,
    }
}

/// Reject contradictory terminal flags before inspecting any progress.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == background_capture_flags_rule(published, cancelled)
))]
pub fn background_capture_flags(published: bool, cancelled: bool) -> bool {
    !published || !cancelled
}

/// Bind the job to its exact view, with a volume recorded before the job is ready.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == background_capture_view_rule(observed, expected, ready, volume)
))]
pub fn background_capture_view(
    observed: (&str, &str, &str),
    expected: (&str, &str, &str),
    ready: bool,
    volume: Option<&str>,
) -> bool {
    observed.0 == expected.0
        && observed.1 == expected.1
        && observed.2 == expected.2
        && (!ready || volume.is_some())
}

/// A recorded upload can be read only after a Ready job has been observed.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == background_capture_upload_rule(job_ready)
))]
pub fn background_capture_upload(job_ready: Option<bool>) -> bool {
    job_ready == Some(true)
}

/// Publication requires the uploaded record after all earlier evidence has been checked.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == background_capture_publication_rule(published, uploaded)
))]
pub fn background_capture_publication(published: bool, uploaded: bool) -> bool {
    !published || uploaded
}

/// Read the original observed snapshot and generation to build an export request.
/// The lower request validator decides whether that generation is usable.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures background_export_inputs_rule(snapshot, generation, read)
))]
pub fn background_export_inputs<T>(
    snapshot: Option<T>,
    generation: Option<u64>,
) -> Option<(T, u64)> {
    match (snapshot, generation) {
        (Some(snapshot), Some(generation)) => Some((snapshot, generation)),
        _ => None,
    }
}
