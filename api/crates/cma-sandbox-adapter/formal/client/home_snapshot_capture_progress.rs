use cma_sandbox_adapter::home_snapshot_capture_progress::*;
use vstd::prelude::*;

verus! {

pub fn check_snapshot_capture_progress(
    previous_stamp: Option<&str>,
    observed_stamp: Option<&str>,
    previously_ready: bool,
    observed_ready: bool,
) {
    let actual = snapshot_capture_progress(previous_stamp, observed_stamp, previously_ready, observed_ready);
    let ghost changed = previous_stamp is Some && (
        observed_stamp is None || observed_stamp->Some_0@ != previous_stamp->Some_0@
    );
    assert((actual is RecheckSource) == (previous_stamp is None) // checks snapshot_capture_progress_rule with check_snapshot_capture_progress in snapshot_progress_preserves_source_before_readiness_and_exact_stamp
        && ((actual is BoundaryChanged) == changed)
        && ((actual is ReadyLost) == (previous_stamp is Some && !changed && previously_ready && !observed_ready))
        && ((actual is Stable) == (previous_stamp is Some && !changed && (!previously_ready || observed_ready)))
        && match actual {
            CaptureProgress::RecheckSource { reject_prior_ready } => reject_prior_ready == previously_ready,
            _ => true,
        });
    proof { reveal_strlit("time-1"); reveal_strlit("time-2"); }
    let first = snapshot_capture_progress(None, Some("time-1"), true, true);
    let moved = snapshot_capture_progress(Some("time-1"), Some("time-2"), true, false);
    let lost = snapshot_capture_progress(Some("time-1"), Some("time-1"), true, false);
    let refuse_after_source = match first {
        CaptureProgress::RecheckSource { reject_prior_ready } => reject_prior_ready,
        _ => false,
    };
    assert(refuse_after_source && moved is BoundaryChanged && lost is ReadyLost);
}

}
