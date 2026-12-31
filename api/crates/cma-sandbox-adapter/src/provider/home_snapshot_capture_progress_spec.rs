verus! {

pub open spec fn snapshot_capture_progress_rule(
    previous_stamp: Option<&str>, observed_stamp: Option<&str>,
    previously_ready: bool, observed_ready: bool, progress: CaptureProgress,
) -> bool {
    if previous_stamp is None {
        match progress {
            CaptureProgress::RecheckSource { reject_prior_ready } => reject_prior_ready == previously_ready,
            _ => false,
        }
    } else if observed_stamp is None || previous_stamp->Some_0@ != observed_stamp->Some_0@ {
        progress is BoundaryChanged
    } else if previously_ready && !observed_ready {
        progress is ReadyLost
    } else {
        progress is Stable
    }
}

}
